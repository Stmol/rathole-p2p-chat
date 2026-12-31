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

pub(crate) const KIND: Kind = Kind::Custom(32187);
pub(crate) const IDENTIFIER: &str = "rathole/devices/v1";
const IMPORT_WINDOW: Duration = Duration::from_secs(7 * 24 * 60 * 60);
pub(crate) const MAX_EVENT_BYTES: usize = 16 * 1024;
const MAX_ACTIVE: usize = 8;
const MAX_SECONDARIES: usize = 64;

pub(crate) mod request;

#[derive(Debug, thiserror::Error)]
#[error("invitation has expired")]
pub(crate) struct Expired;

pub(crate) enum Change {
    Renew,
    Approve(request::Request),
    Revoke(PeerId),
}

fn read_document(input: impl Read) -> Result<String> {
    let mut text = String::new();
    input
        .take((MAX_EVENT_BYTES + 2) as u64)
        .read_to_string(&mut text)
        .context("could not read public document as UTF-8")?;
    if text.ends_with('\n') {
        text.pop();
    }
    ensure!(
        text.len() <= MAX_EVENT_BYTES,
        "public document exceeds {MAX_EVENT_BYTES} bytes"
    );
    Ok(text)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Roster {
    revision: u64,
    expires_at: u64,
    devices: Vec<Device>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    revoked: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Device {
    peer_id: String,
    consent: String,
}

pub(crate) fn canonical_peer(text: &str) -> Result<PeerId> {
    let peer = parse_endpoint_id(text).map_err(|_| anyhow!("invalid device peer ID"))?;
    ensure!(peer.as_str() == text, "noncanonical device peer ID");
    Ok(peer)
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
        let peer = canonical_peer(&self.peer_id)?;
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
    peers: Vec<PeerId>,
    revoked: Vec<PeerId>,
    expires_at: Timestamp,
}

impl VerifiedInvitation {
    #[cfg(test)]
    pub(crate) fn issue(
        account: &Keys,
        device: &iroh::SecretKey,
        issued: Timestamp,
    ) -> Result<Self> {
        Self::update(account, device, None, Change::Renew, issued)
    }

    pub(crate) fn update(
        account: &Keys,
        device: &iroh::SecretKey,
        previous: Option<&Self>,
        change: Change,
        issued: Timestamp,
    ) -> Result<Self> {
        let owner = AccountId::from_public_key(account.public_key())?;
        let mut roster = match previous {
            Some(prior) => {
                prior.verify_owner(owner, device)?;
                let mut retained: Roster = serde_json::from_str(&prior.event.content)
                    .expect("a verified roster has canonical content");
                retained.revision = issued.as_secs();
                retained.expires_at = expiry(issued)?;
                retained
            }
            None => Roster {
                revision: issued.as_secs(),
                expires_at: expiry(issued)?,
                devices: vec![Device::sign(owner, device)],
                revoked: Vec::new(),
            },
        };
        match change {
            Change::Renew => {}
            Change::Approve(request) => {
                let new = request.for_owner(owner)?;
                ensure!(
                    !roster.revoked.contains(&new.peer_id),
                    "device was permanently revoked"
                );
                ensure!(
                    !roster
                        .devices
                        .iter()
                        .any(|device| device.peer_id == new.peer_id),
                    "device is already authorised"
                );
                roster.devices.push(new);
                roster.devices[1..].sort_by(|a, b| a.peer_id.cmp(&b.peer_id));
            }
            Change::Revoke(peer) => {
                let index = roster
                    .devices
                    .iter()
                    .position(|device| device.peer_id == peer.as_str())
                    .context("device is not authorised")?;
                ensure!(index != 0, "cannot revoke the primary device");
                roster.revoked.push(roster.devices.remove(index).peer_id);
                roster.revoked.sort();
            }
        }
        let event = Self::sign(account, roster, issued)?;
        if let Some(previous) = previous {
            event.ensure_successor(previous)?;
        }
        Ok(event)
    }

    fn sign(account: &Keys, roster: Roster, issued: Timestamp) -> Result<Self> {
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
        ensure!(
            (1..=MAX_ACTIVE).contains(&roster.devices.len()),
            "roster requires 1 to {MAX_ACTIVE} active devices"
        );
        ensure!(
            roster.devices.len() - 1 + roster.revoked.len() <= MAX_SECONDARIES,
            "roster exceeds {MAX_SECONDARIES} lifetime secondary devices"
        );
        let peers = roster
            .devices
            .iter()
            .map(|device| device.verify(account))
            .collect::<Result<Vec<_>>>()?;
        let revoked = roster
            .revoked
            .iter()
            .map(|peer| canonical_peer(peer))
            .collect::<Result<Vec<_>>>()?;
        ensure!(
            !peers[1..].contains(&peers[0]) && peers[1..].windows(2).all(|pair| pair[0] < pair[1]),
            "duplicate or unsorted secondary devices"
        );
        ensure!(
            revoked.windows(2).all(|pair| pair[0] < pair[1])
                && !revoked.iter().any(|peer| peers.contains(peer)),
            "duplicate, active or unsorted revoked devices"
        );
        Ok(Self {
            event,
            account,
            peers,
            revoked,
            expires_at: Timestamp::from_secs(roster.expires_at),
        })
    }

    pub(crate) fn read(input: impl Read) -> Result<Self> {
        Self::parse(&read_document(input)?)
    }

    pub(crate) fn verify_owner(&self, account: AccountId, device: &iroh::SecretKey) -> Result<()> {
        ensure!(
            self.account == account && self.primary() == &peer_id_from_secret(device),
            "roster does not match local account and device"
        );
        Ok(())
    }

    pub(crate) fn check_window(&self, now: Timestamp) -> Result<()> {
        ensure!(
            self.event.created_at <= now,
            "invitation issued in the future"
        );
        ensure!(now < self.expires_at, Expired);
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
    pub(crate) fn peers(&self) -> &[PeerId] {
        &self.peers
    }
    pub(crate) fn revoked(&self) -> &[PeerId] {
        &self.revoked
    }
    pub(crate) fn primary(&self) -> &PeerId {
        &self.peers[0]
    }
    pub(crate) fn ensure_successor(&self, previous: &Self) -> Result<()> {
        ensure!(
            self.account == previous.account && self.primary() == previous.primary(),
            "roster would replace account or primary device"
        );
        ensure!(
            self.revision() > previous.revision(),
            "roster revision {} must exceed {}",
            self.revision(),
            previous.revision()
        );
        ensure!(
            previous
                .revoked
                .iter()
                .all(|peer| self.revoked.contains(peer)),
            "roster would discard a withdrawal"
        );
        ensure!(
            previous
                .peers
                .iter()
                .all(|peer| self.peers.contains(peer) || self.revoked.contains(peer)),
            "missing withdrawal for a removed device"
        );
        Ok(())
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
    pub(crate) fn event(&self) -> &Event {
        &self.event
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
pub(crate) fn test_roster(
    account: &Keys,
    devices: &[&iroh::SecretKey],
    revoked: &[PeerId],
    revision: u64,
) -> ConfirmedInvitation {
    let now = Timestamp::from_secs(revision);
    let owner = AccountId::from_public_key(account.public_key()).unwrap();
    let mut roster = Roster {
        revision,
        expires_at: expiry(now).unwrap(),
        devices: devices
            .iter()
            .map(|device| Device::sign(owner, device))
            .collect(),
        revoked: revoked
            .iter()
            .map(|peer| peer.as_str().to_owned())
            .collect(),
    };
    roster.devices[1..].sort_by(|a, b| a.peer_id.cmp(&b.peer_id));
    roster.revoked.sort();
    VerifiedInvitation::sign(account, roster, now)
        .unwrap()
        .confirm(owner, now)
        .unwrap()
}

#[cfg(test)]
pub(crate) fn test_invitation(
    account: &Keys,
    device: &iroh::SecretKey,
    revision: u64,
) -> ConfirmedInvitation {
    test_roster(account, &[device], &[], revision)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_bound_to_both_parties_and_cannot_reverse_a_withdrawal() {
        let account = Keys::generate();
        let primary = iroh::SecretKey::generate();
        let first =
            VerifiedInvitation::issue(&account, &primary, Timestamp::from_secs(10)).unwrap();
        assert!(!first.event.content.contains("revoked"));
        let secondary = iroh::SecretKey::generate();
        let id = peer_id_from_secret(&secondary);
        let json = request::Request::create(first.account(), &secondary).unwrap();
        let approve = || Change::Approve(request::Request::read(json.as_bytes(), &id).unwrap());
        assert!(request::Request::read(json.as_bytes(), first.primary()).is_err());
        assert!(request::Request::read(b"{}".as_slice(), &id).is_err());
        assert!(
            VerifiedInvitation::update(
                &Keys::generate(),
                &primary,
                None,
                approve(),
                Timestamp::from_secs(11)
            )
            .is_err()
        );
        let approved = VerifiedInvitation::update(
            &account,
            &primary,
            Some(&first),
            approve(),
            Timestamp::from_secs(11),
        )
        .unwrap();
        let withdrawn = VerifiedInvitation::update(
            &account,
            &primary,
            Some(&approved),
            Change::Revoke(id.clone()),
            Timestamp::from_secs(12),
        )
        .unwrap();
        assert_eq!(withdrawn.revoked(), std::slice::from_ref(&id));
        assert_eq!(withdrawn.peers(), first.peers());
        assert!(
            VerifiedInvitation::update(
                &account,
                &primary,
                Some(&withdrawn),
                approve(),
                Timestamp::from_secs(13)
            )
            .is_err()
        );
        assert!(first.ensure_successor(&approved).is_err());
        let reset =
            VerifiedInvitation::issue(&account, &primary, Timestamp::from_secs(14)).unwrap();
        assert!(reset.ensure_successor(&approved).is_err());
        assert!(reset.ensure_successor(&withdrawn).is_err());
    }

    #[test]
    fn every_secondary_must_be_authorised_unique_sorted_and_within_bounds() {
        let account = Keys::generate();
        let owner = AccountId::from_public_key(account.public_key()).unwrap();
        let sign = |devices| {
            VerifiedInvitation::sign(
                &account,
                Roster {
                    revision: 1,
                    expires_at: expiry(Timestamp::from_secs(1)).unwrap(),
                    devices,
                    revoked: vec![],
                },
                Timestamp::from_secs(1),
            )
        };
        let key = iroh::SecretKey::generate();
        let device = || Device::sign(owner, &iroh::SecretKey::generate());
        assert!(sign(vec![Device::sign(owner, &key), Device::sign(owner, &key)]).is_err());
        let mut bad = device();
        bad.consent = device().consent;
        assert!(sign(vec![device(), bad]).is_err());
        let mut unsorted = vec![device(), device(), device()];
        unsorted[1..].sort_by(|a, b| b.peer_id.cmp(&a.peer_id));
        assert!(sign(unsorted).is_err());
        let mut too_many: Vec<_> = (0..=MAX_ACTIVE).map(|_| device()).collect();
        too_many[1..].sort_by(|a, b| a.peer_id.cmp(&b.peer_id));
        assert!(sign(too_many).is_err());
    }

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
