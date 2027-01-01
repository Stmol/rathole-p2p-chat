//! Local discovery preferences cannot authorise publication or sharing.
//! Explicit CLI routes may contain sensitive path and query data. Only root
//! destinations enter settings. Hints retain their provenance through search
//! so the network layer must pin public DNS answers before connecting.

use std::{collections::HashSet, fmt};

use anyhow::{Context, Result, ensure};
use url::{Host, Url};

use super::relay::RelaySource;

pub const MAX_RELAYS: usize = 8;

#[derive(Clone, Eq, PartialEq)]
pub(crate) enum NostrEdit {
    Add(String),
    Search { index: usize, enabled: bool },
    Publish { index: usize, enabled: bool },
    Remove { index: usize },
}

impl fmt::Debug for NostrEdit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Add(_) => "NostrEdit::Add(..)",
            Self::Search { .. } => "NostrEdit::Search(..)",
            Self::Publish { .. } => "NostrEdit::Publish(..)",
            Self::Remove { .. } => "NostrEdit::Remove(..)",
        })
    }
}

#[derive(Clone, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct Relay {
    url: Url,
    hint: bool,
}

impl fmt::Debug for Relay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Relay")
            .field("hint", &self.hint)
            .finish_non_exhaustive()
    }
}

impl Relay {
    /// Explicit one-shot destination. Never persist or share this representation.
    pub fn parse(text: &str) -> Result<Self> {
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
        Ok(Self { url, hint: false })
    }

    pub fn saved(text: &str) -> Result<Self> {
        let relay = Self::parse(text)?;
        // Dot segments can disappear entirely in Url::parse.
        let authority = text.split_once("://").expect("checked scheme").1;
        ensure!(
            !authority
                .strip_suffix('/')
                .unwrap_or(authority)
                .contains(['/', '?', '#'])
                && relay.url.path() == "/"
                && relay.url.query().is_none(),
            "expected root relay URL without routing data"
        );
        Ok(relay)
    }

    /// Persistent consent cannot discard a hint's DNS restrictions or
    /// record a one-shot destination's routing data.
    pub(crate) fn ensure_persistable(&self) -> Result<()> {
        ensure!(
            Self::saved(self.as_str())? == *self,
            "cannot persist a request-local relay hint"
        );
        Ok(())
    }

    pub fn url(&self) -> &Url {
        &self.url
    }
    pub fn as_str(&self) -> &str {
        self.url.as_str()
    }
    pub fn is_hint(&self) -> bool {
        self.hint
    }
}

/// Syntax only. Both NIP-05 and hints require a second check of all DNS answers.
pub(crate) fn is_public_domain(domain: &str) -> bool {
    domain.len() <= 253
        && domain.contains('.')
        && domain.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        })
        && matches!(Host::parse(domain), Ok(Host::Domain(parsed)) if parsed == domain)
        && ![".localhost", ".local", ".onion", ".home.arpa"]
            .iter()
            .any(|suffix| domain.ends_with(suffix))
        && domain != "home.arpa"
}

/// A public-name candidate, without a DNS result or permission to connect.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RelayHint(Relay);

impl RelayHint {
    pub fn parse(text: &str) -> Result<Self> {
        let mut relay = Relay::saved(text)?;
        ensure!(
            text.is_ascii()
                && relay.url.scheme() == "wss"
                && relay.url.domain().is_some_and(|name| is_public_domain(name)
                    && ![".internal", ".lan", ".home", ".corp"]
                        .iter()
                        .any(|suffix| name.ends_with(suffix)))
                && u8::try_from(relay.as_str().len()).is_ok(),
            "expected a public WSS relay name fitting a NIP-19 hint"
        );
        relay.hint = true;
        Ok(Self(relay))
    }

    pub fn relay(&self) -> &Relay {
        &self.0
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NostrRow {
    relay: Relay,
    pub source: RelaySource,
    pub search: bool,
    pub publish: bool,
}

impl NostrRow {
    pub fn new(url: &str, source: RelaySource, search: bool, publish: bool) -> Result<Self> {
        Ok(Self {
            relay: Relay::saved(url)?,
            source,
            search,
            publish,
        })
    }

    pub fn relay(&self) -> &Relay {
        &self.relay
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NostrPolicy {
    pub built_in_version: u8,
    rows: Vec<NostrRow>,
}

impl NostrPolicy {
    pub fn new(built_in_version: u8, rows: Vec<NostrRow>) -> Result<Self> {
        ensure!(
            rows.len() <= MAX_RELAYS,
            "network.nostr.relays exceeds {MAX_RELAYS} rows"
        );
        let mut seen = HashSet::new();
        for (index, row) in rows.iter().enumerate() {
            ensure!(
                seen.insert(row.relay.url()),
                "duplicate network.nostr.relays[{index}].url"
            );
        }
        Ok(Self {
            built_in_version,
            rows,
        })
    }

    pub fn shipped() -> Self {
        let rows = [
            ("wss://relay.primal.net", true),
            ("wss://relay.snort.social", false),
            ("wss://relay.nostr.net", false),
        ]
        .into_iter()
        .map(|(url, publish)| {
            NostrRow::new(url, RelaySource::BuiltIn, true, publish)
                .expect("valid shipped Nostr URL")
        })
        .collect();
        Self::new(1, rows).expect("bounded unique shipped Nostr policy")
    }

    pub fn rows(&self) -> &[NostrRow] {
        &self.rows
    }

    pub fn search(&self) -> SearchRelays {
        SearchRelays(
            self.rows
                .iter()
                .filter(|row| row.search)
                .map(|row| row.relay.clone())
                .collect(),
        )
    }

    /// A saved row takes precedence even when explicitly disabled. Never
    /// re-offer a disabled operator through the one-time index route.
    pub(crate) fn additional_name_index(&self) -> Option<RelayHint> {
        let index = RelayHint::parse("wss://relay.ditto.pub/").expect("valid public index");
        self.rows
            .iter()
            .all(|row| row.relay.url() != index.relay().url())
            .then_some(index)
    }

    pub fn can_publish(&self, relay: &Relay) -> bool {
        self.publication_relays()
            .any(|candidate| candidate == relay)
    }

    pub(crate) fn publication_relays(&self) -> impl Iterator<Item = &Relay> {
        self.rows
            .iter()
            .filter(|row| row.publish)
            .map(NostrRow::relay)
    }
}

/// A request-local selection. Adding a hint never modifies saved policy.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchRelays(Vec<Relay>);

impl SearchRelays {
    /// Preserve the provenance of each exact offer, including public DNS
    /// checks for the optional index. An equivalent saved URL cannot replace it.
    pub(crate) fn selected(offered: &[Relay], selected: Vec<Relay>) -> Result<Self> {
        ensure!(
            (1..=MAX_RELAYS).contains(&selected.len()),
            "select 1 to {MAX_RELAYS} relays"
        );
        for (index, relay) in selected.iter().enumerate() {
            ensure!(
                offered.contains(relay),
                "unknown search relay at index {index}"
            );
            ensure!(
                !selected[..index].iter().any(|r| r.url() == relay.url()),
                "duplicate search relay at index {index}"
            );
        }
        Ok(Self(selected))
    }

    pub fn explicit(relay: Relay) -> Self {
        Self(vec![relay])
    }
    pub fn relays(&self) -> &[Relay] {
        &self.0
    }

    pub fn approve_hint(&mut self, hint: &RelayHint) -> Result<()> {
        ensure!(
            self.0.len() < MAX_RELAYS,
            "search would exceed {MAX_RELAYS} relays"
        );
        ensure!(
            !self.0.iter().any(|relay| relay.url() == hint.relay().url()),
            "duplicate search relay"
        );
        self.0.push(hint.relay().clone());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_explicit_routes_accept_tokens_and_only_local_policy_accepts_private_hosts() {
        for route in [
            "wss://a.test/p/..",
            "wss://a.test/?",
            "wss://a.test/@alice?token=SECRET",
        ] {
            let relay = Relay::parse(route).unwrap();
            assert!(!format!("{relay:?}").contains("SECRET"));
            assert!(Relay::saved(route).is_err());
            assert!(RelayHint::parse(route).is_err());
        }
        for private in [
            "ws://127.0.0.1:8080",
            "wss://[::1]",
            "wss://host.local",
            "wss://server.lan",
            "wss://localhost",
            "wss://192.168.0.1",
        ] {
            Relay::saved(private).unwrap();
            assert!(RelayHint::parse(private).is_err());
        }
        for invalid in [
            "wss://@a.test",
            "wss://a.test/#",
            "ws://127.1",
            "wss:///a.test",
        ] {
            assert!(Relay::saved(invalid).is_err());
        }
    }

    #[test]
    fn approved_hints_have_request_scope_and_share_the_selection_limit() {
        let policy = NostrPolicy::shipped();
        let mut search = policy.search();
        assert_eq!(search.relays().len(), 3);
        assert!(policy.can_publish(&search.relays()[0]));
        assert!(!policy.can_publish(&search.relays()[1]));
        assert!(
            search
                .approve_hint(&RelayHint::parse("wss://RELAY.primal.net:443").unwrap())
                .is_err()
        );
        for index in 3..MAX_RELAYS {
            let hint = RelayHint::parse(&format!("wss://r{index}.test")).unwrap();
            search.approve_hint(&hint).unwrap();
            assert!(search.relays()[index].is_hint());
        }
        assert!(
            search
                .approve_hint(&RelayHint::parse("wss://another.test").unwrap())
                .is_err()
        );
        assert_eq!(policy.search().relays().len(), 3);
        let rows = (0..=MAX_RELAYS)
            .map(|i| {
                NostrRow::new(&format!("wss://r{i}.test"), RelaySource::User, false, false).unwrap()
            })
            .collect();
        assert!(NostrPolicy::new(1, rows).is_err());
    }
}
