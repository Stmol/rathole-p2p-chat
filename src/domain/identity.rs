//! Separate canonical account and transport identifiers.

use serde::{Deserialize, Serialize};

/// A public, canonical peer identity used by contacts and views.
///
/// Only [`crate::network::identity`] may construct this from an untrusted string.
#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub struct PeerId(
    /// Canonical textual Iroh endpoint identifier.
    String,
);

impl PeerId {
    /// Wraps an already canonical peer identifier.
    ///
    /// Callers should use [`crate::network::identity::parse_endpoint_id`] for
    /// user-provided strings. This constructor is intentionally small so
    /// trusted values can cross module boundaries without reparsing them.
    pub fn from_canonical(value: String) -> Self {
        Self(value)
    }

    /// Returns the canonical textual representation of the peer identifier.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A validated Nostr signing identity. Only canonical NIP-19 npubs cross
/// textual account boundaries, never hex peer IDs or private keys.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct AccountId(nostr::key::PublicKey);

impl AccountId {
    pub const NPUB_LEN: usize = 63;

    pub fn from_public_key(key: nostr::key::PublicKey) -> anyhow::Result<Self> {
        key.xonly()
            .map_err(|_| anyhow::anyhow!("invalid Nostr account public key"))?;
        Ok(Self(key))
    }

    pub fn parse_npub(text: &str) -> anyhow::Result<Self> {
        use nostr::nips::nip19::FromBech32;
        anyhow::ensure!(text.len() == Self::NPUB_LEN, "incorrect npub length");
        let key = nostr::key::PublicKey::from_bech32(text)
            .map_err(|_| anyhow::anyhow!("invalid account npub"))?;
        let account = Self::from_public_key(key)?;
        anyhow::ensure!(account.npub() == text, "noncanonical account npub");
        Ok(account)
    }

    /// NIP-01 authors and NIP-05 name mappings use the full lowercase key.
    pub fn hex(self) -> String {
        self.0.to_hex()
    }

    pub fn npub(self) -> String {
        use nostr::nips::nip19::ToBech32;
        self.0
            .to_bech32()
            .expect("a validated 32-byte public key fits NIP-19")
    }

    pub(super) fn public_key(self) -> nostr::key::PublicKey {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nostr::nips::nip19::ToBech32;

    #[test]
    fn only_canonical_curve_keys_are_account_identifiers() {
        let key = nostr::key::Keys::generate().public_key();
        let text = key.to_bech32().unwrap();
        assert_eq!(AccountId::parse_npub(&text).unwrap().npub(), text);
        for invalid in [
            text.to_uppercase(),
            key.to_hex(),
            format!("{text}\n"),
            nostr::key::PublicKey::from_slice(&[255; 32])
                .unwrap()
                .to_bech32()
                .unwrap(),
        ] {
            assert!(AccountId::parse_npub(&invalid).is_err());
        }
    }
}
