//! One connection per NIP-01 subscription. A shared absolute deadline covers
//! resolution, handshake and reads. Dropping collection closes every socket,
//! though an OS resolver already running may outlive the deadline.
//! Hints require approval and a fresh public DNS pin even after export checks.

use super::nip05::Destination;
use crate::{
    domain::{
        friend::NameQuery,
        identity::AccountId,
        nostr::{Relay, RelayHint, SearchRelays},
    },
    invitation::{IDENTIFIER, KIND, VerifiedInvitation},
};
use anyhow::{Context, Result, bail};
use futures_util::{SinkExt, StreamExt, future::join_all};
use nostr::{
    event::{Event, Kind},
    message::{MachineReadablePrefix, RelayMessage},
    types::Timestamp,
};
use serde_json::{Value, json};
use std::{net::SocketAddr, time::Duration};
use tokio::{
    net::{TcpStream, lookup_host},
    time::{Instant, timeout, timeout_at},
};
use tokio_tungstenite::{
    Connector, MaybeTlsStream, WebSocketStream, client_async_tls_with_config,
    tungstenite::{Error, Message, protocol::WebSocketConfig},
};

pub(crate) mod evidence;
use evidence::Evidence;

const MAX_BYTES: usize = 64 * 1024;
pub(crate) const MAX_MESSAGES: usize = 64;
pub(crate) const NAME_LIMIT: usize = 20;
pub(crate) const DEADLINE: Duration = Duration::from_secs(10);
const SUBSCRIPTION: &str = "rathole";
type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

#[derive(Debug, thiserror::Error)]
pub(crate) enum SubmissionError {
    #[error("relay does not support name search")]
    Unsupported,
    #[error("relay deadline exceeded")]
    Timeout,
    #[error("relay unavailable: {0}")]
    Unavailable(String),
    #[error("invalid relay exchange: {0}")]
    Invalid(String),
    #[error(transparent)]
    InvalidSignature(evidence::InvalidSignature),
}

impl SubmissionError {
    pub(crate) fn retryable(&self) -> bool {
        matches!(self, Self::Timeout | Self::Unavailable(_))
    }
}

use SubmissionError::{Invalid, Unavailable};
impl From<Error> for SubmissionError {
    fn from(error: Error) -> Self {
        match error {
            Error::Io(source) => Unavailable(format!("relay I/O error: {source}")),
            Error::Http(response) => {
                let status = response.status();
                let message = format!("relay handshake returned HTTP {}", status.as_u16());
                if status.is_server_error() || matches!(status.as_u16(), 408 | 429) {
                    Unavailable(message)
                } else {
                    Invalid(message)
                }
            }
            Error::Tls(_) => Invalid("TLS verification or handshake failed".into()),
            Error::Capacity(_) => Invalid("exceeded WebSocket capacity".into()),
            Error::ConnectionClosed
            | Error::AlreadyClosed
            | Error::Protocol(
                tokio_tungstenite::tungstenite::error::ProtocolError::ResetWithoutClosingHandshake,
            ) => Unavailable("relay disconnected".into()),
            _ => Invalid("invalid WebSocket exchange".into()),
        }
    }
}

async fn hint_destination(relay: &Relay) -> Result<Destination> {
    let url = relay.url();
    let host = url.domain().context("hint requires a public domain")?;
    Destination::resolve(host, url.port_or_known_default().expect("WSS has a port")).await
}

pub(crate) async fn validate_hint(hint: &RelayHint) -> Result<()> {
    timeout(DEADLINE, hint_destination(hint.relay()))
        .await
        .context("hint DNS deadline exceeded")??;
    Ok(())
}

async fn connect(relay: &Relay) -> Result<Socket, SubmissionError> {
    let url = relay.url();
    let destination = if relay.is_hint() {
        hint_destination(relay).await.map_err(|error| {
            if error.is::<std::io::Error>() {
                Unavailable(format!("DNS lookup failed: {error}"))
            } else {
                Invalid(format!("invalid hint destination: {error}"))
            }
        })?
    } else {
        let port = url.port_or_known_default().expect("WS and WSS have ports");
        let addresses = match url.host().expect("validated relay host") {
            url::Host::Domain(host) => lookup_host((host, port))
                .await
                .map_err(|e| Unavailable(format!("DNS lookup failed: {e}")))?
                .collect(),
            url::Host::Ipv4(ip) => vec![SocketAddr::new(ip.into(), port)],
            url::Host::Ipv6(ip) => vec![SocketAddr::new(ip.into(), port)],
        };
        Destination {
            addresses,
            roots: super::trusted_roots(),
        }
    };
    handshake(relay, destination).await
}

async fn handshake(relay: &Relay, destination: Destination) -> Result<Socket, SubmissionError> {
    let stream = TcpStream::connect(destination.addresses.as_slice())
        .await
        .map_err(|e| Unavailable(format!("TCP connect failed: {e}")))?;
    let config = WebSocketConfig::default()
        .max_frame_size(Some(MAX_BYTES))
        .max_message_size(Some(MAX_BYTES));
    let tls = super::tls_config(destination.roots)
        .map_err(|e| Invalid(format!("TLS configuration: {e}")))?;
    Ok(client_async_tls_with_config(
        relay.as_str(),
        stream,
        Some(config),
        Some(Connector::Rustls(tls.into())),
    )
    .await?
    .0)
}

pub(crate) struct Publisher {
    socket: Socket,
    deadline: Instant,
}

impl Publisher {
    pub(crate) async fn send(mut self, event: &Event) -> Result<(), SubmissionError> {
        if Instant::now() >= self.deadline {
            return Err(SubmissionError::Timeout);
        }
        timeout_at(
            self.deadline,
            exchange(&mut self.socket, Exchange::Publish(event)),
        )
        .await
        .map_err(|_| SubmissionError::Timeout)?
    }
}

impl Relay {
    pub(crate) async fn connect_publication(&self) -> Result<Publisher, SubmissionError> {
        let deadline = Instant::now() + DEADLINE;
        let socket = timeout_at(deadline, connect(self))
            .await
            .map_err(|_| SubmissionError::Timeout)??;
        Ok(Publisher { socket, deadline })
    }
    pub(crate) async fn publish(&self, event: &Event) -> Result<(), SubmissionError> {
        self.connect_publication().await?.send(event).await
    }

    pub(crate) async fn roster(&self, account: AccountId) -> Result<VerifiedInvitation> {
        let subscription = subscribe(
            self,
            Filter::Author(account, KIND),
            Instant::now() + DEADLINE,
        )
        .await;
        subscription.source.require_complete()?;
        evidence::roster(&subscription.events, None, Timestamp::now())
    }

    pub(crate) async fn profile(&self, account: AccountId, name: &str) -> Result<Profile> {
        let subscription = subscribe(
            self,
            Filter::Author(account, Kind::Metadata),
            Instant::now() + DEADLINE,
        )
        .await;
        subscription.source.require_complete()?;
        evidence::profile(&subscription.events, name, Timestamp::now())
    }
}

#[derive(Debug)]
pub(crate) enum Profile {
    Missing,
    Matching(Evidence),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SourceStatus {
    Unsupported,
    InvalidSignature,
    Complete,
    Empty,
    Unavailable(String),
    Incomplete(String),
    Invalid(String),
}

#[derive(Debug)]
pub struct Source {
    pub relay: Relay,
    pub kind: Kind,
    pub status: SourceStatus,
}

struct Subscription {
    source: Source,
    events: Vec<Evidence>,
}

impl Source {
    pub(crate) fn require_complete(&self) -> Result<()> {
        match &self.status {
            SourceStatus::Complete | SourceStatus::Empty => Ok(()),
            SourceStatus::Unsupported => bail!(SubmissionError::Unsupported),
            SourceStatus::InvalidSignature => bail!(evidence::InvalidSignature),
            SourceStatus::Unavailable(error)
            | SourceStatus::Incomplete(error)
            | SourceStatus::Invalid(error) => bail!("relay subscription failed: {error}"),
        }
    }
}

pub(crate) struct Observations {
    account: AccountId,
    subscriptions: Vec<Subscription>,
}

pub(crate) struct IndexResults {
    pub sources: Vec<Source>,
    pub profiles: Vec<(AccountId, Evidence)>,
    pub rejected: usize,
}

/// Only these indexes receive the text. Return verified winners in public-key
/// order, leaving retained history, local name matching and the merged limit
/// to the caller. No subscription or query survives this request.
pub(crate) async fn search_names(relays: &SearchRelays, query: &NameQuery) -> IndexResults {
    let deadline = Instant::now() + DEADLINE;
    let subscriptions = join_all(
        relays
            .relays()
            .iter()
            .map(|relay| subscribe(relay, Filter::Name(query), deadline)),
    )
    .await;
    evidence::index_results(subscriptions, Timestamp::now())
}

/// Profile reads disclose only the selected account key and the metadata
/// filter. All connections end with the same deadline or caller cancellation.
pub(crate) async fn collect_profiles(relays: &[Relay], account: AccountId) -> Observations {
    let deadline = Instant::now() + DEADLINE;
    let subscriptions = join_all(
        relays
            .iter()
            .map(|relay| subscribe(relay, Filter::Author(account, Kind::Metadata), deadline)),
    )
    .await;
    Observations {
        account,
        subscriptions,
    }
}

pub(crate) async fn collect(
    relays: &SearchRelays,
    account: AccountId,
    profiles: Option<&SearchRelays>,
    deadline: Instant,
) -> Observations {
    let rosters = relays
        .relays()
        .iter()
        .map(|relay| subscribe(relay, Filter::Author(account, KIND), deadline));
    let names = profiles
        .into_iter()
        .flat_map(SearchRelays::relays)
        .map(|relay| subscribe(relay, Filter::Author(account, Kind::Metadata), deadline));
    let subscriptions = join_all(rosters.chain(names)).await;
    Observations {
        account,
        subscriptions,
    }
}

#[derive(Clone, Copy)]
enum Filter<'a> {
    Author(AccountId, Kind),
    Name(&'a NameQuery),
}

impl Filter<'_> {
    fn kind(self) -> Kind {
        match self {
            Self::Author(_, kind) => kind,
            Self::Name(_) => Kind::Metadata,
        }
    }

    fn request(self) -> Value {
        let mut filter = json!({"kinds":[self.kind()]});
        match self {
            Self::Author(account, kind) => {
                filter["authors"] = json!([account.hex()]);
                if kind == KIND {
                    filter["#d"] = json!([IDENTIFIER]);
                }
            }
            Self::Name(query) => {
                filter["search"] = json!(query.as_str());
                filter["limit"] = json!(NAME_LIMIT);
            }
        }
        json!(["REQ", SUBSCRIPTION, filter])
    }
}

async fn subscribe(relay: &Relay, filter: Filter<'_>, deadline: Instant) -> Subscription {
    let mut events = Vec::new();
    let result = timeout_at(deadline, async {
        if Instant::now() >= deadline {
            return Err(SubmissionError::Timeout);
        }
        let mut socket = connect(relay).await?;
        if Instant::now() >= deadline {
            return Err(SubmissionError::Timeout);
        }
        exchange(
            &mut socket,
            Exchange::Query {
                filter,
                events: &mut events,
            },
        )
        .await
    })
    .await
    .unwrap_or(Err(SubmissionError::Timeout));
    let status = match result {
        Ok(()) if events.is_empty() => SourceStatus::Empty,
        Ok(()) => SourceStatus::Complete,
        Err(SubmissionError::Unsupported) => SourceStatus::Unsupported,
        Err(SubmissionError::InvalidSignature(_)) => SourceStatus::InvalidSignature,
        Err(e @ Invalid(_)) => SourceStatus::Invalid(e.to_string()),
        Err(e) if events.is_empty() => SourceStatus::Unavailable(e.to_string()),
        Err(e) => SourceStatus::Incomplete(e.to_string()),
    };
    Subscription {
        source: Source {
            relay: relay.clone(),
            kind: filter.kind(),
            status,
        },
        events,
    }
}

enum Exchange<'a> {
    Query {
        filter: Filter<'a>,
        events: &'a mut Vec<Evidence>,
    },
    Publish(&'a Event),
}

async fn exchange(socket: &mut Socket, mut operation: Exchange<'_>) -> Result<(), SubmissionError> {
    let outgoing = match &operation {
        Exchange::Query { filter, .. } => filter.request(),
        Exchange::Publish(event) => json!(["EVENT", event]),
    };
    socket.send(Message::text(outgoing.to_string())).await?;
    for _ in 0..MAX_MESSAGES {
        let frame = socket
            .next()
            .await
            .ok_or_else(|| Unavailable("disconnected before completion".into()))??;
        let text = match frame {
            Message::Text(text) => text,
            Message::Ping(_) | Message::Pong(_) => continue,
            Message::Close(_) => return Err(Unavailable("closed before completion".into())),
            _ => return Err(Invalid("expected a text message".into())),
        };
        let reply: RelayMessage =
            serde_json::from_str(&text).map_err(|_| Invalid("invalid relay message".into()))?;
        if serde_json::to_value(&reply).expect("serializable NIP-01 frame")
            != serde_json::from_str::<Value>(&text).map_err(|_| Invalid("invalid JSON".into()))?
        {
            return Err(Invalid(
                "unexpected relay fields or noncanonical event values".into(),
            ));
        }
        match (&mut operation, reply) {
            (
                Exchange::Query { filter, events },
                RelayMessage::Event {
                    subscription_id,
                    event,
                },
            ) if subscription_id.as_str() == SUBSCRIPTION => {
                let evidence =
                    Evidence::authenticate(*filter, event.into_owned()).map_err(|error| {
                        if error.is::<evidence::InvalidSignature>() {
                            SubmissionError::InvalidSignature(evidence::InvalidSignature)
                        } else {
                            Invalid(error.to_string())
                        }
                    })?;
                if !events
                    .iter()
                    .any(|existing| existing.event().id == evidence.event().id)
                {
                    events.push(evidence);
                }
            }
            (Exchange::Query { .. }, RelayMessage::EndOfStoredEvents(id))
                if id.as_str() == SUBSCRIPTION =>
            {
                return Ok(());
            }
            (
                Exchange::Publish(expected),
                RelayMessage::Ok {
                    event_id, status, ..
                },
            ) if expected.id == event_id => {
                return if status {
                    Ok(())
                } else {
                    Err(Invalid(format!(
                        "relay rejected event {}",
                        event_id.to_hex()
                    )))
                };
            }
            (
                Exchange::Query {
                    filter: Filter::Name(_),
                    ..
                },
                RelayMessage::Closed {
                    subscription_id,
                    message,
                },
            ) if subscription_id.as_str() == SUBSCRIPTION
                && MachineReadablePrefix::parse(&message)
                    == Some(MachineReadablePrefix::Unsupported) =>
            {
                return Err(SubmissionError::Unsupported);
            }
            (
                Exchange::Query {
                    filter: Filter::Name(_),
                    ..
                },
                RelayMessage::Notice(message),
            ) if unsupported_search(&message) => {
                return Err(SubmissionError::Unsupported);
            }
            (_, RelayMessage::Closed { .. }) => {
                return Err(Invalid("relay closed subscription".into()));
            }
            _ => {
                return Err(Invalid(
                    "unexpected response or mismatched subscription or event ID".into(),
                ));
            }
        }
    }
    Err(Invalid(format!("relay exceeded {MAX_MESSAGES} messages")))
}

fn unsupported_search(message: &str) -> bool {
    // NOTICE has no subscription ID. Only a specific refusal of the
    // search filter can describe this request as unsupported.
    message.eq_ignore_ascii_case("unknown filter: search")
        || message.eq_ignore_ascii_case("search not supported")
}
#[cfg(test)]
mod tests;
