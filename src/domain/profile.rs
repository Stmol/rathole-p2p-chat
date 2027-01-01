//! Public names and a strict subset of NIP-19. Parsing does no I/O and authorises no
//! lookup. A hint is never a substitute for an authenticated account.

use anyhow::{Result, anyhow, ensure};
use nostr::{
    nips::nip19::{FromBech32, Nip19Profile, ToBech32},
    types::url::RelayUrl,
};
use unicode_width::UnicodeWidthChar;

use super::{
    contact::Alias,
    identity::AccountId,
    nostr::{MAX_RELAYS, RelayHint},
};

pub(crate) const MAX_PROFILE_BYTES: usize = 4096;

/// Check before displaying search input or passing it to a name resolver.
pub fn has_secret_prefix(text: &str) -> bool {
    ["nsec1", "ncryptsec1"].iter().any(|prefix| {
        text.get(..prefix.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
    })
}

/// Local display names and pasted fragments can embed a secret after
/// arbitrary Unicode text, including punctuation without whitespace.
pub fn contains_secret(text: &str) -> bool {
    text.char_indices()
        .any(|(index, _)| has_secret_prefix(&text[index..]))
}

/// A public label can neither disclose pasted key material nor impersonate
/// the hexadecimal transport identity hidden by the application.
pub(crate) fn public_name(value: String) -> Result<Alias> {
    let label = Alias::new(value)?;
    ensure!(
        can_display_publicly(&label),
        "public names must be visible and cannot contain keys"
    );
    Ok(label)
}

pub(crate) fn can_display_publicly(label: &Alias) -> bool {
    let text = label.as_str();
    text.chars()
        .any(|c| !c.is_whitespace() && c.width().is_some_and(|cells| cells > 0))
        && !contains_secret(text)
        && !contains_hex_key(text)
}

fn contains_hex_key(text: &str) -> bool {
    text.split(|c: char| !c.is_ascii_hexdigit())
        .any(|run| run.len() >= 64)
}

/// A 32-byte Iroh ID can also be pasted as an unpadded base32 token.
pub(crate) fn contains_encoded_key(text: &str) -> bool {
    contains_hex_key(text)
        || text
            .to_ascii_uppercase()
            .as_bytes()
            .windows(data_encoding::BASE32_NOPAD.encode_len(32))
            .any(|window| {
                data_encoding::BASE32_NOPAD
                    .decode_mut(window, &mut [0; 32])
                    .is_ok()
            })
}

/// A canonical nprofile can contain just the public key.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PublicIdFormat {
    Npub,
    Nprofile,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublicProfile {
    format: PublicIdFormat,
    account: AccountId,
    hints: Vec<RelayHint>,
}

impl PublicProfile {
    pub fn parse(text: &str) -> Result<Self> {
        ensure!(
            text.len() <= MAX_PROFILE_BYTES,
            "public profile exceeds {MAX_PROFILE_BYTES} bytes"
        );
        if text.starts_with("npub1") {
            return Ok(Self::npub(AccountId::parse_npub(text)?));
        }
        ensure!(
            text.starts_with("nprofile1"),
            "expected a public npub or nprofile"
        );
        let profile = Nip19Profile::from_bech32(text).map_err(|_| anyhow!("invalid nprofile"))?;
        // The codec skips duplicate keys, unknown TLVs and malformed URLs
        // and can replace invalid UTF-8. Require exact canonical bytes before
        // trusting even one field, including the key.
        ensure!(
            profile.to_bech32().is_ok_and(|encoded| encoded == text),
            "noncanonical nprofile"
        );
        ensure!(
            profile.relays.len() <= MAX_RELAYS,
            "too many nprofile hints"
        );
        let hints = profile
            .relays
            .iter()
            .map(|url| RelayHint::parse(url.as_str()))
            .collect::<Result<Vec<_>>>()?;
        Self::nprofile(AccountId::from_public_key(profile.public_key)?, hints)
    }

    pub(crate) fn format(&self) -> PublicIdFormat {
        self.format
    }

    pub fn account(&self) -> AccountId {
        self.account
    }
    pub fn hints(&self) -> &[RelayHint] {
        &self.hints
    }

    pub(crate) fn selected(account: AccountId, hints: &[RelayHint]) -> Result<Self> {
        if hints.is_empty() {
            return Ok(Self::npub(account));
        }
        Self::nprofile(account, hints.to_vec())
    }

    fn npub(account: AccountId) -> Self {
        Self {
            format: PublicIdFormat::Npub,
            account,
            hints: vec![],
        }
    }

    fn nprofile(account: AccountId, hints: Vec<RelayHint>) -> Result<Self> {
        ensure!(hints.len() <= MAX_RELAYS, "too many nprofile hints");
        for (index, hint) in hints.iter().enumerate() {
            ensure!(
                !hints[..index].contains(hint),
                "duplicate nprofile hint at index {index}"
            );
        }
        Ok(Self {
            format: PublicIdFormat::Nprofile,
            account,
            hints,
        })
    }

    pub(crate) fn encode(&self) -> Result<String> {
        if self.format == PublicIdFormat::Npub {
            return Ok(self.account.npub());
        }
        let relays = self
            .hints
            .iter()
            .map(|hint| {
                RelayUrl::parse(hint.relay().as_str())
                    .map_err(|_| anyhow!("unsupported NIP-19 relay"))
            })
            .collect::<Result<Vec<_>>>()?;
        let encoded = Nip19Profile::new(self.account.public_key(), relays)
            .to_bech32()
            .map_err(|_| anyhow!("cannot encode selected nprofile"))?;
        ensure!(
            Self::parse(&encoded)? == *self,
            "encoded nprofile differs from preview"
        );
        Ok(encoded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn official_nip19_vector_preserves_account_and_order() {
        // https://github.com/nostr-protocol/nips/blob/master/19.md#examples
        let profile = PublicProfile::parse("nprofile1qqsrhuxx8l9ex335q7he0f09aej04zpazpl0ne2cgukyawd24mayt8gpp4mhxue69uhhytnc9e3k7mgpz4mhxue69uhkg6nzv9ejuumpv34kytnrdaksjlyr9p").unwrap();
        assert_eq!(
            profile.account().hex(),
            "3bf0c63fcb93463407af97a5e5ee64fa883d107ef9e558472c4eb9aaaefa459d"
        );
        assert_eq!(
            profile
                .hints()
                .iter()
                .map(|hint| hint.relay().as_str())
                .collect::<Vec<_>>(),
            ["wss://r.x.com/", "wss://djbas.sadkb.com/"]
        );
    }

    #[test]
    fn rejects_lossy_tlv_decoding_and_never_echoes_input() {
        // Official public key followed by duplicate key, unknown field,
        // invalid UTF-8, empty relay and truncated value, with valid checksums.
        for input in [
            "nprofile1qqsrhuxx8l9ex335q7he0f09aej04zpazpl0ne2cgukyawd24mayt8gqyqalp33lewf5vdq847t6te0wvnags0gs0mu72kz8938tn24wlfze68e3ux3",
            "nprofile1qqsrhuxx8l9ex335q7he0f09aej04zpazpl0ne2cgukyawd24mayt8trqqxrva70",
            "nprofile1qqsrhuxx8l9ex335q7he0f09aej04zpazpl0ne2cgukyawd24mayt8gpq8lsfplutk",
            "nprofile1qqsrhuxx8l9ex335q7he0f09aej04zpazpl0ne2cgukyawd24mayt8gpqqcndacp",
            "nprofile1qqsrhuxx8l9ex335q7he0f09aej04zpazpl0ne2cgukyawd24mayt8gpq5qqj9sqar",
            "nsec1SECRET",
            "ncryptsec1SECRET",
            &"x".repeat(MAX_PROFILE_BYTES + 1),
        ] {
            let error = PublicProfile::parse(input).unwrap_err();
            assert!(!format!("{error:#?}").contains(input));
        }
    }
}
