//! Relay server configuration for the chat transport.
//!
//! These types are plain application data: they hold no Iroh types and perform no
//! network work. The network layer converts an enabled [`RelayServer`] entry into
//! the relay URL type Iroh accepts, so relay configuration can be stored,
//! displayed, and edited without depending on the runtime.
//!
//! Relay configuration is a local policy input, not a report of reachability:
//! nothing here claims that a relay is online or that the endpoint currently uses
//! it.

use serde::{Deserialize, Serialize};

/// Scope for row indices across both editors, including temporary mode changes.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct SettingsRevision(u64);

impl SettingsRevision {
    pub(crate) fn next(self) -> Self {
        Self(self.0.checked_add(1).expect("settings revision exhausted"))
    }
}

#[derive(Clone, Eq, PartialEq)]
pub(crate) enum IrohEdit {
    Add(String),
    Enable { index: usize, enabled: bool },
    Remove { index: usize },
}

impl std::fmt::Debug for IrohEdit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Add(_) => "IrohEdit::Add(..)",
            Self::Enable { .. } => "IrohEdit::Enable(..)",
            Self::Remove { .. } => "IrohEdit::Remove(..)",
        })
    }
}

/// Distinguishes shipped bootstrap relay configuration from user additions.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RelaySource {
    /// Relay shipped with this binary.
    BuiltIn,
    /// Relay added by the local user.
    User,
}

/// Revision of the relay set shipped with this binary.
///
/// Stored alongside persisted relay configuration so a future binary can migrate
/// an older shipped set without discarding user entries.
pub const BUILT_IN_RELAY_SET_VERSION: u8 = 1;

/// A relay endpoint available to the transport layer.
///
/// `enabled` is local policy only. A disabled entry stays in configuration so the
/// user can re-enable it, but it is never configured on the Iroh endpoint.
///
/// Every field is required in the serialized form. Relay configuration is an
/// internal surface with no compatibility promise, so a document that omits a
/// field is rejected rather than completed with a default: a silently defaulted
/// `enabled` would revive a relay the user deliberately switched off.
#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RelayServer {
    /// Relay URL in the textual form Iroh accepts.
    pub url: String,
    /// Whether this relay came from the shipped set or from the local user.
    pub source: RelaySource,
    /// Whether the transport may use this relay.
    pub enabled: bool,
}

impl std::fmt::Debug for RelayServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RelayServer")
            .field("source", &self.source)
            .field("enabled", &self.enabled)
            .finish_non_exhaustive()
    }
}

impl RelayServer {
    /// Settings rows have already passed the public relay URL parser.
    pub(crate) fn origin(&self) -> String {
        url::Url::parse(&self.url)
            .expect("validated relay URL")
            .origin()
            .ascii_serialization()
    }

    /// Creates an enabled relay entry from its URL and origin.
    pub fn new(url: impl Into<String>, source: RelaySource) -> Self {
        Self {
            url: url.into(),
            source,
            enabled: true,
        }
    }
}

/// The public relays shipped with this binary.
///
/// These are the same development relays Iroh selects by default. They bootstrap
/// connectivity; they are not an authority, and the official Iroh documentation
/// recommends dedicated relays for production traffic.
pub fn built_in_relays() -> Vec<RelayServer> {
    [
        "https://use1-1.relay.n0.iroh.link.",
        "https://usw1-1.relay.n0.iroh.link.",
        "https://euc1-1.relay.n0.iroh.link.",
        "https://aps1-1.relay.n0.iroh.link.",
    ]
    .into_iter()
    .map(|url| RelayServer::new(url, RelaySource::BuiltIn))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_relays_are_enabled_and_labelled_as_built_in() {
        let relays = built_in_relays();
        assert_eq!(relays.len(), 4);
        for relay in &relays {
            assert!(relay.enabled);
            assert_eq!(relay.source, RelaySource::BuiltIn);
            assert!(relay.url.starts_with("https://"));
        }
    }

    /// A fully specified relay entry round-trips.
    #[test]
    fn relay_entry_with_every_field_round_trips() {
        let entry = RelayServer::new("https://relay.example.test.", RelaySource::BuiltIn);
        let encoded = toml::to_string(&entry).unwrap();
        assert_eq!(toml::from_str::<RelayServer>(&encoded).unwrap(), entry);
    }
}
