//! Offline Rathole authorisations. Stored evidence proves both signatures.
//! A fresh, independently confirmed import is required to grant access.

use std::{io::Read, time::Duration};

use anyhow::{Context, Result, anyhow, ensure};
use data_encoding::HEXLOWER;
use nostr::{
    event::{Event, EventBuilder, FinalizeEvent, Kind, Tag},
    key::Keys,
    types::Timestamp,
};
use serde::{Deserialize, Serialize};

use crate::{
    domain::identity::{AccountId, PeerId},
    network::identity::{parse_endpoint_id, peer_id_from_secret, peer_id_to_endpoint_id},
};

const KIND: Kind = Kind::Custom(32187);
const IDENTIFIER: &str = "rathole/devices/v1";
const IMPORT_WINDOW: Duration = Duration::from_secs(7 * 24 * 60 * 60);
pub(crate) const MAX_EVENT_BYTES: usize = 16 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Roster {
    revision: u64,
    expires_at: u64,
    devices: [Device; 1],
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Device {
    peer_id: String,
    consent: String,
}

fn statement(account: AccountId, peer: &PeerId) -> String {
    format!(
        "rathole/device-consent/v1\n{}\n{}",
        account.npub(),
        peer.as_str()
    )
}

impl Device {
    fn sign(account: AccountId, key: &iroh::SecretKey) -> Self {
        let peer = peer_id_from_secret(key);
        let signature = key.sign(statement(account, &peer).as_bytes());
        Self {
            peer_id: peer.as_str().to_owned(),
            consent: HEXLOWER.encode(&signature.to_bytes()),
        }
    }

    fn verify(&self, account: AccountId) -> Result<PeerId> {
        let peer =
            parse_endpoint_id(&self.peer_id).map_err(|_| anyhow!("invalid invitation peer ID"))?;
        ensure!(
            peer.as_str() == self.peer_id,
            "noncanonical invitation peer ID"
        );
        let bytes = HEXLOWER
            .decode(self.consent.as_bytes())
            .context("invalid device signature encoding")?;
        let signature = iroh::Signature::try_from(bytes.as_slice())
            .context("invalid device signature length")?;
        peer_id_to_endpoint_id(&peer)?
            .verify(statement(account, &peer).as_bytes(), &signature)
            .context("invalid device consent signature")?;
        Ok(peer)
    }
}

fn expiry(issued: Timestamp) -> Result<u64> {
    ensure!(issued.as_secs() > 0, "invitation revision must be positive");
    issued
        .as_secs()
        .checked_add(IMPORT_WINDOW.as_secs())
        .context("invitation expiry overflow")
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct VerifiedInvitation {
    event: Event,
    account: AccountId,
    peer: PeerId,
    expires_at: Timestamp,
}

impl VerifiedInvitation {
    pub(crate) fn issue(
        account: &Keys,
        device: &iroh::SecretKey,
        issued: Timestamp,
    ) -> Result<Self> {
        let roster = Roster {
            revision: issued.as_secs(),
            expires_at: expiry(issued)?,
            devices: [Device::sign(
                AccountId::from_public_key(account.public_key())?,
                device,
            )],
        };
        let event = EventBuilder::new(KIND, serde_json::to_string(&roster)?)
            .tag(Tag::identifier(IDENTIFIER))
            .custom_created_at(issued)
            .finalize(account)
            .context("could not sign invitation")?;
        Self::verify(event)
    }

    /// Revalidate persisted public evidence without extending its import window.
    pub(crate) fn parse(json: &str) -> Result<Self> {
        ensure!(
            json.len() <= MAX_EVENT_BYTES,
            "invitation exceeds {MAX_EVENT_BYTES} bytes"
        );
        let event: Event =
            serde_json::from_str(json).map_err(|_| anyhow!("malformed invitation event"))?;
        ensure!(
            serde_json::to_string(&event)? == json,
            "noncanonical invitation event"
        );
        Self::verify(event)
    }

    fn verify(event: Event) -> Result<Self> {
        ensure!(
            event.kind == KIND && event.tags.as_slice() == [Tag::identifier(IDENTIFIER)],
            "wrong invitation kind or scope"
        );
        event
            .verify()
            .context("invalid invitation event ID or signature")?;
        let account = AccountId::from_public_key(event.pubkey)?;
        let roster: Roster =
            serde_json::from_str(&event.content).map_err(|_| anyhow!("malformed device roster"))?;
        ensure!(
            serde_json::to_string(&roster)? == event.content,
            "noncanonical device roster"
        );
        ensure!(
            roster.revision == event.created_at.as_secs()
                && roster.expires_at == expiry(event.created_at)?,
            "invalid roster revision or expiry"
        );
        let peer = roster.devices[0].verify(account)?;
        Ok(Self {
            event,
            account,
            peer,
            expires_at: Timestamp::from_secs(roster.expires_at),
        })
    }

    pub(crate) fn read(input: impl Read) -> Result<Self> {
        let mut text = String::new();
        input
            .take((MAX_EVENT_BYTES + 2) as u64)
            .read_to_string(&mut text)
            .context("could not read invitation as UTF-8")?;
        Self::parse(text.strip_suffix('\n').unwrap_or(&text))
    }

    pub(crate) fn check_window(&self, now: Timestamp) -> Result<()> {
        ensure!(
            self.event.created_at <= now,
            "invitation issued in the future"
        );
        ensure!(now < self.expires_at, "invitation has expired");
        Ok(())
    }

    pub(crate) fn confirm(
        self,
        expected: AccountId,
        now: Timestamp,
    ) -> Result<ConfirmedInvitation> {
        self.check_window(now)?;
        ensure!(
            self.account == expected,
            "invitation author does not match expected npub"
        );
        Ok(ConfirmedInvitation(self))
    }

    pub(crate) fn account(&self) -> AccountId {
        self.account
    }
    pub(crate) fn peer(&self) -> &PeerId {
        &self.peer
    }
    pub(crate) fn revision(&self) -> u64 {
        self.event.created_at.as_secs()
    }
    pub(crate) fn expires_at(&self) -> u64 {
        self.expires_at.as_secs()
    }
    pub(crate) fn event_id(&self) -> String {
        self.event.id.to_hex()
    }
    pub(crate) fn json(&self) -> String {
        serde_json::to_string(&self.event).expect("verified Nostr event is serializable")
    }
}

pub(crate) struct ConfirmedInvitation(VerifiedInvitation);

impl ConfirmedInvitation {
    pub(crate) fn into_verified(self, now: Timestamp) -> Result<VerifiedInvitation> {
        self.0.check_window(now)?;
        Ok(self.0)
    }
}

#[cfg(test)]
pub(crate) fn test_invitation(
    account: &Keys,
    device: &iroh::SecretKey,
    revision: u64,
) -> ConfirmedInvitation {
    let now = Timestamp::from_secs(revision);
    let invitation = VerifiedInvitation::issue(account, device, now).unwrap();
    let expected = invitation.account();
    invitation.confirm(expected, now).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_fresh_confirmed_event_grants_access() {
        let issued = Timestamp::from_secs(100);
        let event =
            VerifiedInvitation::issue(&Keys::generate(), &iroh::SecretKey::generate(), issued)
                .unwrap();
        let text = event.json();
        let parsed = VerifiedInvitation::read(format!("{text}\n").as_bytes()).unwrap();
        assert_eq!(parsed.json(), text);
        assert!(parsed.check_window(Timestamp::from_secs(99)).is_err());
        assert!(parsed.check_window(parsed.expires_at).is_err());
        assert!(
            parsed
                .check_window(Timestamp::from_secs(parsed.expires_at() - 1))
                .is_ok()
        );
        let other = AccountId::from_public_key(Keys::generate().public_key()).unwrap();
        assert!(parsed.clone().confirm(other, issued).is_err());
        assert!(parsed.confirm(event.account(), issued).is_ok());
        for malformed in [
            format!("{text}\n\n"),
            format!(" {text}"),
            "x".repeat(MAX_EVENT_BYTES + 1),
            format!("{{\"unknown\":1,{}", &text[1..]),
        ] {
            assert!(VerifiedInvitation::read(malformed.as_bytes()).is_err());
        }
    }

    #[test]
    fn both_signatures_scope_and_canonical_content_are_mandatory() {
        let account = Keys::generate();
        let issued = Timestamp::from_secs(100);
        let event = VerifiedInvitation::issue(&account, &iroh::SecretKey::generate(), issued)
            .unwrap()
            .event;
        let mut tampered = event.clone();
        tampered.content.push(' ');
        assert!(VerifiedInvitation::verify(tampered).is_err());
        let sign = |author: &Keys, tag: &str, content: &str| {
            EventBuilder::new(KIND, content)
                .tag(Tag::identifier(tag))
                .custom_created_at(issued)
                .finalize(author)
                .unwrap()
        };
        let other = sign(&Keys::generate(), IDENTIFIER, &event.content);
        let mut forged = event.clone();
        forged.sig = other.sig;
        assert!(VerifiedInvitation::verify(forged).is_err());
        assert!(VerifiedInvitation::verify(other).is_err());
        assert!(VerifiedInvitation::verify(sign(&account, "unrelated", &event.content)).is_err());
        assert!(
            VerifiedInvitation::verify(sign(&account, IDENTIFIER, &format!("{} ", event.content)))
                .is_err()
        );
        let mut roster: Roster = serde_json::from_str(&event.content).unwrap();
        roster.expires_at += 1;
        assert!(
            VerifiedInvitation::verify(sign(
                &account,
                IDENTIFIER,
                &serde_json::to_string(&roster).unwrap()
            ))
            .is_err()
        );
    }
}
