//! Combines device-only contacts with independently approved signed invitations.
//!
//! The application holds the profile lock across each offline mutation and for
//! the lifetime of a live session. An edit writes exactly one document. Removed
//! approvals retain their signed revision so a replay cannot grant access.

use std::{
    collections::HashSet,
    fs::File,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use nostr::types::Timestamp;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{ContactRepository, TomlContactRepository, sync_public_parent, write_public};
use crate::{
    domain::{
        contact::Contact,
        identity::{AccountId, PeerId},
    },
    invitation::{ConfirmedInvitation, VerifiedInvitation},
    network::identity::peer_id_to_endpoint_id,
};

const VERSION: u8 = 1;
const MAX_RECORDS: usize = 256;
const MAX_BYTES: u64 = 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u8,
    friends: Vec<Approval>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Approval {
    #[serde(serialize_with = "encode_event", deserialize_with = "verify_event")]
    event: VerifiedInvitation,
    active: bool,
}

fn encode_event<S: Serializer>(
    event: &VerifiedInvitation,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&event.json())
}

fn verify_event<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<VerifiedInvitation, D::Error> {
    let json = String::deserialize(deserializer)?;
    VerifiedInvitation::parse(&json).map_err(serde::de::Error::custom)
}

impl Approval {
    fn contact(&self) -> Contact {
        Contact::approved(self.event.peer().clone(), self.event.account())
    }
}

pub(crate) struct FriendRepository {
    devices: TomlContactRepository,
    path: PathBuf,
    own_account: AccountId,
    own_peer: PeerId,
}

impl FriendRepository {
    pub(crate) fn new(directory: &Path, own_account: AccountId, own_peer: PeerId) -> Self {
        Self {
            devices: TomlContactRepository::new(directory.join("contacts.toml")),
            path: directory.join("friends.json"),
            own_account,
            own_peer,
        }
    }

    fn document(&self) -> Result<Document> {
        let file = match File::open(&self.path) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Ok(Document {
                    version: VERSION,
                    friends: Vec::new(),
                });
            }
            Err(error) => return Err(error).context("could not open friends.json"),
        };
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .context("could not read friends.json")?;
        ensure!(
            bytes.len() as u64 <= MAX_BYTES,
            "friends.json exceeds {MAX_BYTES} bytes"
        );
        let document: Document = serde_json::from_slice(&bytes).map_err(|error| {
            anyhow::anyhow!(
                "invalid friends.json or signed evidence at line {}, column {}",
                error.line(),
                error.column()
            )
        })?;
        ensure!(
            document.version == VERSION,
            "unsupported friends.json version {}",
            document.version
        );
        ensure!(
            serde_json::to_vec(&document)? == bytes,
            "noncanonical friends.json"
        );
        Ok(document)
    }

    /// Check the combined set both before use and before any edit. Compare
    /// authenticated endpoint values, including alternate spellings from v1.
    fn validate(&self, devices: &[Contact], document: &Document) -> Result<()> {
        ensure!(
            document.friends.len() <= MAX_RECORDS,
            "friends.json exceeds {MAX_RECORDS} records"
        );
        let mut accounts = HashSet::from([self.own_account]);
        let mut endpoints = HashSet::from([peer_id_to_endpoint_id(&self.own_peer)?]);
        for contact in devices {
            ensure!(
                endpoints.insert(peer_id_to_endpoint_id(contact.peer_id())?),
                "local or duplicate device in contacts.toml"
            );
        }
        for approval in &document.friends {
            let event = &approval.event;
            ensure!(
                accounts.insert(event.account()),
                "local or duplicate account in friends.json"
            );
            ensure!(
                event.peer() != &self.own_peer,
                "local device in friends.json"
            );
            if approval.active {
                ensure!(
                    endpoints.insert(peer_id_to_endpoint_id(event.peer())?),
                    "invited device already belongs to a contact"
                );
            }
        }
        Ok(())
    }

    fn snapshot(&self) -> Result<(Vec<Contact>, Document)> {
        let devices = self.devices.load()?;
        let document = self.document()?;
        self.validate(&devices, &document)?;
        Ok((devices, document))
    }

    fn save(&self, document: &Document) -> Result<()> {
        let bytes = serde_json::to_vec(document)?;
        ensure!(
            bytes.len() as u64 <= MAX_BYTES,
            "friends.json exceeds {MAX_BYTES} bytes"
        );
        write_public(&self.path, &bytes).context("could not save friends.json")
    }

    /// Only a fresh, explicitly confirmed invitation may add or renew a grant.
    pub(crate) fn accept(&self, invitation: ConfirmedInvitation) -> Result<()> {
        self.accept_with_clock(invitation, Timestamp::now)
    }

    fn accept_with_clock(
        &self,
        invitation: ConfirmedInvitation,
        now: impl FnOnce() -> Timestamp,
    ) -> Result<()> {
        let (devices, mut document) = self.snapshot()?;
        // Unlocking the keychain and verifying existing records can outlast the import window.
        let event = invitation.into_verified(now())?;
        if let Some(previous) = document
            .friends
            .iter_mut()
            .find(|row| row.event.account() == event.account())
        {
            if previous.active && previous.event.event_id() == event.event_id() {
                return sync_public_parent(&self.path)
                    .context("could not confirm durability of friends.json");
            }
            ensure!(
                event.revision() > previous.event.revision(),
                "invitation revision {} must exceed recorded revision {}",
                event.revision(),
                previous.event.revision()
            );
            ensure!(
                event.peer() == previous.event.peer(),
                "an invitation cannot replace an account's device"
            );
            *previous = Approval {
                event,
                active: true,
            };
        } else {
            document.friends.push(Approval {
                event,
                active: true,
            });
        }
        self.validate(&devices, &document)?;
        self.save(&document)
    }
}

impl ContactRepository for FriendRepository {
    fn load(&self) -> Result<Vec<Contact>> {
        let (mut devices, document) = self.snapshot()?;
        devices.extend(
            document
                .friends
                .iter()
                .filter(|row| row.active)
                .map(Approval::contact),
        );
        devices.sort_by(|a, b| a.peer_id().cmp(b.peer_id()));
        Ok(devices)
    }

    fn replace(&self, contacts: &[Contact]) -> Result<()> {
        let (mut existing, mut document) = self.snapshot()?;
        let (mut devices, approved): (Vec<_>, Vec<_>) = contacts
            .iter()
            .cloned()
            .partition(|contact| contact.account_id().is_none());
        let mut retained = 0;
        let mut removed = false;
        for row in document.friends.iter_mut().filter(|row| row.active) {
            if approved.contains(&row.contact()) {
                retained += 1;
            } else {
                row.active = false;
                removed = true;
            }
        }
        ensure!(
            retained == approved.len(),
            "unapproved or duplicate signed contact in session update"
        );
        existing.sort_by(|a, b| a.peer_id().cmp(b.peer_id()));
        devices.sort_by(|a, b| a.peer_id().cmp(b.peer_id()));
        self.validate(&devices, &document)?;
        if devices != existing {
            ensure!(
                !removed,
                "contact edit spans both contacts.toml and friends.json"
            );
            self.devices.replace(&devices)?;
        } else if removed {
            self.save(&document)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{invitation::test_invitation, network::identity::peer_id_from_secret};
    use iroh::SecretKey;
    use nostr::key::Keys;
    use std::fs;

    fn account(keys: &Keys) -> AccountId {
        AccountId::from_public_key(keys.public_key()).unwrap()
    }

    fn repository(path: &Path) -> FriendRepository {
        FriendRepository::new(
            path,
            account(&Keys::generate()),
            peer_id_from_secret(&SecretKey::generate()),
        )
    }

    fn during_window() -> Timestamp {
        Timestamp::from_secs(12)
    }

    #[test]
    fn an_invitation_expiring_during_profile_access_does_not_grant_permission() {
        let dir = tempfile::tempdir().unwrap();
        let repo = repository(dir.path());
        let event =
            VerifiedInvitation::issue(&Keys::generate(), &SecretKey::generate(), during_window())
                .unwrap();
        let expiry = Timestamp::from_secs(event.expires_at());
        let account = event.account();
        let invitation = event.confirm(account, during_window()).unwrap();
        let result = repo.accept_with_clock(invitation, || expiry);
        assert!(result.unwrap_err().to_string().contains("expired"));
        assert!(!repo.path.exists());
    }

    #[test]
    fn removal_survives_reload_without_changing_other_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let repo = repository(dir.path());
        let ordinary = Contact::new(peer_id_from_secret(&SecretKey::generate()));
        repo.replace(std::slice::from_ref(&ordinary)).unwrap();
        let original = fs::read(repo.devices.path()).unwrap();
        let alice = Keys::generate();
        let device = SecretKey::generate();
        let approve = |revision| {
            repo.accept_with_clock(test_invitation(&alice, &device, revision), during_window)
        };
        approve(10).unwrap();
        let initial = fs::read(&repo.path).unwrap();
        approve(10).unwrap();
        assert_eq!(fs::read(&repo.path).unwrap(), initial);
        assert!(approve(9).is_err());
        let bob = Keys::generate();
        repo.accept_with_clock(
            test_invitation(&bob, &SecretKey::generate(), 12),
            during_window,
        )
        .unwrap();
        let mut contacts = repo.load().unwrap();
        assert_eq!(contacts.len(), 3);
        contacts.retain(|c| c.account_id() != Some(account(&alice)));
        repo.replace(&contacts).unwrap();
        assert!(approve(10).is_err());
        assert_eq!(repo.load().unwrap(), contacts);
        assert_eq!(fs::read(repo.devices.path()).unwrap(), original);
        let removed = fs::read(&repo.path).unwrap();
        contacts.retain(|c| c != &ordinary);
        repo.replace(&contacts).unwrap();
        assert_eq!(fs::read(&repo.path).unwrap(), removed);
        assert_eq!(repo.load().unwrap(), contacts);
        assert!(repo.devices.load().unwrap().is_empty());
        approve(11).unwrap();
        assert_eq!(repo.load().unwrap().len(), 2);
    }

    #[test]
    fn conflicting_grants_and_mixed_edits_never_modify_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let local = Keys::generate();
        let local_device = SecretKey::generate();
        let repo = FriendRepository::new(
            dir.path(),
            account(&local),
            peer_id_from_secret(&local_device),
        );
        let alice = Keys::generate();
        let bob = Keys::generate();
        let device = SecretKey::generate();
        let other = SecretKey::generate();
        let raw = Contact::new(peer_id_from_secret(&other));
        repo.replace(std::slice::from_ref(&raw)).unwrap();
        repo.accept_with_clock(test_invitation(&alice, &device, 2), during_window)
            .unwrap();
        let before = repo.load().unwrap();
        for bad in [
            test_invitation(&local, &SecretKey::generate(), 1),
            test_invitation(&bob, &local_device, 1),
            test_invitation(&bob, &other, 1),
            test_invitation(&bob, &device, 1),
            test_invitation(&alice, &SecretKey::generate(), 2),
            test_invitation(&alice, &SecretKey::generate(), 3),
        ] {
            assert!(repo.accept_with_clock(bad, during_window).is_err());
        }
        assert!(repo.replace(&[]).is_err());
        let mut duplicate = before.clone();
        duplicate.push(Contact::new(peer_id_from_secret(&device)));
        assert!(repo.replace(&duplicate).is_err());
        assert_eq!(repo.load().unwrap(), before);
        repo.devices
            .replace(&[raw, Contact::new(peer_id_from_secret(&device))])
            .unwrap();
        assert!(repo.load().is_err());
    }

    #[test]
    fn corrupted_or_oversized_storage_cannot_grant_access() {
        let dir = tempfile::tempdir().unwrap();
        let repo = repository(dir.path());
        repo.accept_with_clock(
            test_invitation(&Keys::generate(), &SecretKey::generate(), 1),
            during_window,
        )
        .unwrap();
        let mut document: serde_json::Value =
            serde_json::from_slice(&fs::read(&repo.path).unwrap()).unwrap();
        let mut event: serde_json::Value =
            serde_json::from_str(document["friends"][0]["event"].as_str().unwrap()).unwrap();
        event["sig"] = serde_json::Value::String("0".repeat(128));
        document["friends"][0]["event"] = serde_json::Value::String(event.to_string());
        for corrupt in [
            document.to_string().into_bytes(),
            b"{".to_vec(),
            br#"{"version":2,"friends":[]}"#.to_vec(),
            br#"{"version":1,"friends":[],"unknown":true}"#.to_vec(),
            vec![b' '; usize::try_from(MAX_BYTES).unwrap() + 1],
        ] {
            fs::write(&repo.path, corrupt).unwrap();
            assert!(repo.load().is_err());
        }
    }
}
