//! A single NIP-01 exchange per connection. Only the selected relay is
//! contacted. Stored results are unusable until matching EOSE and validation.
//! Never propagate arbitrary server text or response bodies to the terminal.

use std::{collections::BTreeMap, time::Duration};

use anyhow::{Context, Result, anyhow, bail, ensure};
use futures_util::{SinkExt, StreamExt};
use nostr::{
    event::{Event, Kind},
    message::RelayMessage,
    types::Timestamp,
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_tungstenite::{
    Connector, connect_async_tls_with_config,
    tungstenite::{Message, protocol::WebSocketConfig},
};
use url::{Host, Url};

use crate::{
    domain::identity::AccountId,
    invitation::{IDENTIFIER, KIND, VerifiedInvitation},
};

const MAX_BYTES: usize = 64 * 1024;
const MAX_MESSAGES: usize = 64;
const DEADLINE: Duration = Duration::from_secs(10);
const SUBSCRIPTION: &str = "rathole";

pub(crate) struct Relay(Url);

pub(crate) enum Profile {
    Missing,
    Matching,
}

enum Exchange<'a> {
    Query(Value),
    Publish(&'a Event),
}

impl Relay {
    pub(crate) fn parse(text: &str) -> Result<Self> {
        ensure!(
            !text.contains('\\') && !text.chars().any(|c| c.is_control() || c.is_whitespace()),
            "invalid relay URL"
        );
        // URL normalisation can discard empty userinfo or skip extra leading slashes.
        let (scheme, remainder) = text
            .split_once("://")
            .context("missing relay URL scheme separator")?;
        let authority = remainder
            .split(['/', '?', '#'])
            .next()
            .filter(|value| !value.is_empty())
            .context("empty relay authority")?;
        ensure!(
            !authority.contains('@'),
            "invalid relay authority or embedded credentials"
        );
        let url = Url::parse(text).context("invalid relay URL")?;
        ensure!(
            url.username().is_empty() && url.password().is_none(),
            "embedded relay credentials"
        );
        ensure!(
            url.fragment().is_none() && url.host().is_some() && url.port() != Some(0),
            "relay requires a host and valid port without a fragment"
        );
        let loopback = match url.host() {
            Some(Host::Ipv4(ip)) => ip.is_loopback(),
            Some(Host::Ipv6(ip)) => ip.is_loopback(),
            _ => false,
        };
        let host = url.host_str().expect("relay host checked above");
        let literal = authority
            .strip_prefix(host)
            .is_some_and(|tail| tail.is_empty() || tail.starts_with(':'));
        ensure!(
            scheme == "wss" || (scheme == "ws" && literal && loopback),
            "use wss:// for Nostr relays or ws:// with a loopback IP"
        );
        Ok(Self(url))
    }

    pub(crate) async fn roster(&self, account: AccountId) -> Result<VerifiedInvitation> {
        let events = self.query(account, KIND).await?;
        let mut latest = None;
        for event in events.into_values() {
            let next = VerifiedInvitation::parse(&serde_json::to_string(&event)?)?;
            if let Some(previous) = &latest {
                next.ensure_successor(previous)?;
            }
            latest = Some(next);
        }
        let roster = latest.context("no signed Rathole roster on selected relay")?;
        roster.check_window(Timestamp::now())?;
        Ok(roster)
    }

    pub(crate) async fn profile(&self, account: AccountId, name: &str) -> Result<Profile> {
        #[derive(Deserialize)]
        struct Metadata {
            nip05: String,
        }

        let Some((_, event)) = self.query(account, Kind::Metadata).await?.pop_last() else {
            return Ok(Profile::Missing);
        };
        ensure!(
            event.content.trim_start().starts_with('{'),
            "signed profile must be a JSON object"
        );
        let metadata: Metadata = serde_json::from_str(&event.content)
            .map_err(|_| anyhow!("invalid profile or missing nip05 identifier"))?;
        ensure!(
            metadata.nip05 == name,
            "signed profile lists a different nip05 identifier"
        );
        Ok(Profile::Matching)
    }

    async fn query(&self, account: AccountId, kind: Kind) -> Result<BTreeMap<Timestamp, Event>> {
        let mut filter = json!({"authors":[account.hex()], "kinds":[kind]});
        if kind == KIND {
            filter["#d"] = json!([IDENTIFIER]);
        }
        let events = self.exchange(Exchange::Query(filter)).await?;
        let mut ordered = BTreeMap::<Timestamp, Event>::new();
        for event in events {
            ensure!(
                event.kind == kind && AccountId::from_public_key(event.pubkey)? == account,
                "unexpected relay event kind or author"
            );
            ensure!(event.created_at <= Timestamp::now(), "future relay event");
            event
                .verify()
                .context("invalid relay event signature or ID")?;
            if let Some(previous) = ordered.get(&event.created_at) {
                ensure!(
                    previous.id == event.id,
                    "conflicting signed events at the same revision"
                );
            } else {
                ordered.insert(event.created_at, event);
            }
        }
        Ok(ordered)
    }

    pub(crate) async fn publish(&self, event: &Event) -> Result<()> {
        self.exchange(Exchange::Publish(event)).await?;
        Ok(())
    }

    async fn exchange(&self, operation: Exchange<'_>) -> Result<Vec<Event>> {
        tokio::time::timeout(DEADLINE, self.transfer(operation))
            .await
            .context("relay deadline exceeded")?
    }

    async fn transfer(&self, operation: Exchange<'_>) -> Result<Vec<Event>> {
        let config = WebSocketConfig::default()
            .max_frame_size(Some(MAX_BYTES))
            .max_message_size(Some(MAX_BYTES));
        let tls = super::tls_config(super::trusted_roots())?;
        let (mut socket, _) = connect_async_tls_with_config(
            self.0.as_str(),
            Some(config),
            false,
            Some(Connector::Rustls(tls.into())),
        )
        .await
        .map_err(relay_error)?;
        let outgoing = match &operation {
            Exchange::Query(filter) => json!(["REQ", SUBSCRIPTION, filter]),
            Exchange::Publish(event) => json!(["EVENT", event]),
        };
        socket
            .send(Message::text(outgoing.to_string()))
            .await
            .map_err(relay_error)?;
        let mut events = Vec::new();
        for _ in 0..MAX_MESSAGES {
            let frame = socket
                .next()
                .await
                .context("relay disconnected before completion")?
                .map_err(relay_error)?;
            let text = match frame {
                Message::Text(text) => text,
                Message::Ping(_) | Message::Pong(_) => continue,
                Message::Close(_) => bail!("relay closed before completion"),
                _ => bail!("relay must send text messages"),
            };
            let reply: RelayMessage =
                serde_json::from_str(&text).map_err(|_| anyhow!("invalid relay message"))?;
            // Accept reordered event properties but reject lossy decoding,
            // including ignored extension fields or trailing array members.
            ensure!(
                serde_json::to_value(&reply)? == serde_json::from_str::<Value>(&text)?,
                "unexpected relay fields or noncanonical event values"
            );
            match (&operation, reply) {
                (
                    Exchange::Query(_),
                    RelayMessage::Event {
                        subscription_id,
                        event,
                    },
                ) if subscription_id.as_str() == SUBSCRIPTION => events.push(event.into_owned()),
                (Exchange::Query(_), RelayMessage::EndOfStoredEvents(id))
                    if id.as_str() == SUBSCRIPTION =>
                {
                    return Ok(events);
                }
                (
                    Exchange::Publish(expected),
                    RelayMessage::Ok {
                        event_id, status, ..
                    },
                ) if expected.id == event_id => {
                    ensure!(status, "relay rejected event {}", event_id.to_hex());
                    return Ok(events);
                }
                (_, RelayMessage::Closed { .. }) => bail!("relay closed subscription"),
                _ => bail!("unexpected relay response or mismatched subscription or event ID"),
            }
        }
        bail!("relay exceeded {MAX_MESSAGES} messages")
    }
}

fn relay_error(error: tokio_tungstenite::tungstenite::Error) -> anyhow::Error {
    use tokio_tungstenite::tungstenite::Error;
    match error {
        Error::Io(source) => anyhow!("relay I/O error: {source}"),
        Error::Http(response) => anyhow!(
            "relay handshake returned HTTP {}",
            response.status().as_u16()
        ),
        Error::Tls(_) => anyhow!("relay TLS verification or handshake failed"),
        Error::Capacity(_) => anyhow!("relay exceeded WebSocket capacity"),
        _ => anyhow!("invalid WebSocket exchange"),
    }
}

#[cfg(test)]
mod tests;
