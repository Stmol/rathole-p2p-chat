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
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::DeserializeOwned};

use super::{ContactRepository, TomlContactRepository, sync_public_parent, write_public};
use crate::{
    domain::{
        contact::Contact,
        identity::{AccountId, PeerId},
    },
    invitation::{ConfirmedInvitation, VerifiedInvitation},
    network::identity::peer_id_to_endpoint_id,
};

const VERSION: u8 = 2;
pub(super) const MAX_RECORDS: usize = 256;
pub(super) const MAX_ACTIVE_DEVICES: usize = 256;
const MAX_BYTES: u64 = 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document<T = Vec<PeerId>> {
    version: u8,
    friends: Vec<Approval<T>>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Approval<T = Vec<PeerId>> {
    #[serde(serialize_with = "encode_event", deserialize_with = "verify_event")]
    event: VerifiedInvitation,
    active: T,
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
    fn full(event: VerifiedInvitation) -> Self {
        Self {
            active: event.peers().to_vec(),
            event,
        }
    }

    fn contacts(&self) -> impl Iterator<Item = Contact> + '_ {
        self.active
            .iter()
            .map(|peer| Contact::approved(peer.clone(), self.event.account()))
    }
}

fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    serde_json::from_slice(bytes).map_err(|error| {
        anyhow::anyhow!(
            "invalid friends.json or signed evidence at line {}, column {}",
            error.line(),
            error.column()
        )
    })
}

impl<T: DeserializeOwned + Serialize> Document<T> {
    fn canonical(bytes: &[u8]) -> Result<Self> {
        let document: Self = decode(bytes)?;
        ensure!(
            document.friends.len() <= MAX_RECORDS,
            "friends.json exceeds {MAX_RECORDS} records"
        );
        ensure!(
            serde_json::to_vec(&document)? == bytes,
            "noncanonical friends.json"
        );
        Ok(document)
    }
}

impl Document {
    fn parse(bytes: &[u8]) -> Result<Self> {
        #[derive(Deserialize)]
        struct Header {
            version: u8,
        }
        match decode::<Header>(bytes)?.version {
            VERSION => Self::canonical(bytes),
            1 => {
                let old = Document::<bool>::canonical(bytes)?;
                let mut friends = Vec::with_capacity(old.friends.len());
                for approval in old.friends {
                    let event = approval.event;
                    ensure!(
                        event.peers().len() == 1 && event.revoked().is_empty(),
                        "multi-device evidence in v1 friends.json"
                    );
                    let active = if approval.active {
                        event.peers().to_vec()
                    } else {
                        Vec::new()
                    };
                    friends.push(Approval { event, active });
                }
                Ok(Self {
                    version: VERSION,
                    friends,
                })
            }
            version => anyhow::bail!("unsupported friends.json version {version}"),
        }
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
        Document::parse(&bytes)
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
        let mut active_count = 0;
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
                !event.peers().contains(&self.own_peer),
                "local device in friends.json"
            );
            active_count += approval.active.len();
            ensure!(
                active_count <= MAX_ACTIVE_DEVICES,
                "friends.json exceeds {MAX_ACTIVE_DEVICES} active devices"
            );
            // A local decision may only remove entries from the signed order.
            let mut signed = event.peers().iter();
            for peer in &approval.active {
                ensure!(
                    signed.any(|candidate| candidate == peer),
                    "invalid or out-of-order local approval in friends.json"
                );
                ensure!(
                    endpoints.insert(peer_id_to_endpoint_id(peer)?),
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
    /// Report locally disabled devices that would regain access before
    /// committing the new roster. A failed report leaves permissions unchanged.
    pub(crate) fn accept(
        &self,
        invitation: ConfirmedInvitation,
        before_save: impl FnOnce(&VerifiedInvitation, &[PeerId]) -> Result<()>,
    ) -> Result<()> {
        self.accept_with_clock(invitation, Timestamp::now, before_save)
    }

    fn accept_with_clock(
        &self,
        invitation: ConfirmedInvitation,
        now: impl Fn() -> Timestamp,
        before_save: impl FnOnce(&VerifiedInvitation, &[PeerId]) -> Result<()>,
    ) -> Result<()> {
        let (devices, mut document) = self.snapshot()?;
        // Unlocking the keychain and verifying existing records can outlast the import window.
        let event = invitation.into_verified(now())?;
        let report = |event: &VerifiedInvitation, restored: &[PeerId]| {
            before_save(event, restored)?;
            // A blocked output stream can outlive the remaining import window.
            event.check_window(now())
        };
        let mut restored = Vec::new();
        let index = if let Some(index) = document
            .friends
            .iter()
            .position(|row| row.event.account() == event.account())
        {
            let previous = &mut document.friends[index];
            if previous.event.event_id() == event.event_id() {
                ensure!(
                    previous.active == event.peers(),
                    "a newer invitation is required after local removal"
                );
                report(&event, &[])?;
                return sync_public_parent(&self.path)
                    .context("could not confirm durability of friends.json");
            }
            event.ensure_successor(&previous.event)?;
            restored.extend(
                event
                    .peers()
                    .iter()
                    .filter(|peer| {
                        previous.event.peers().contains(peer) && !previous.active.contains(peer)
                    })
                    .cloned(),
            );
            *previous = Approval::full(event);
            index
        } else {
            document.friends.push(Approval::full(event));
            document.friends.len() - 1
        };
        self.validate(&devices, &document)?;
        report(&document.friends[index].event, &restored)?;
        self.save(&document)
    }
}

impl ContactRepository for FriendRepository {
    fn load(&self) -> Result<Vec<Contact>> {
        let (mut devices, document) = self.snapshot()?;
        devices.extend(document.friends.iter().flat_map(Approval::contacts));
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
        for row in &mut document.friends {
            row.active.retain(|peer| {
                let keep = approved.iter().any(|contact| {
                    contact.account_id() == Some(row.event.account()) && contact.peer_id() == peer
                });
                removed |= !keep;
                keep
            });
            retained += row.active.len();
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
    use crate::{
        invitation::{test_invitation, test_roster},
        network::identity::peer_id_from_secret,
    };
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

    fn report_ok(_: &VerifiedInvitation, _: &[PeerId]) -> Result<()> {
        Ok(())
    }

    #[test]
    fn canonical_v1_decisions_survive_until_the_next_signed_change() {
        let dir = tempfile::tempdir().unwrap();
        let repo = repository(dir.path());
        let owner = Keys::generate();
        let device = SecretKey::generate();
        let event = test_invitation(&owner, &device, 10)
            .into_verified(during_window())
            .unwrap();
        for active in [true, false] {
            let bytes = serde_json::to_vec(&Document {
                version: 1,
                friends: vec![Approval {
                    event: event.clone(),
                    active,
                }],
            })
            .unwrap();
            fs::write(&repo.path, &bytes).unwrap();
            assert_eq!(repo.load().unwrap().len(), usize::from(active));
            assert_eq!(
                repo.accept_with_clock(
                    test_invitation(&owner, &device, 10),
                    during_window,
                    report_ok
                )
                .is_ok(),
                active
            );
            assert_eq!(fs::read(&repo.path).unwrap(), bytes);
            repo.accept_with_clock(
                test_invitation(&owner, &device, 11),
                during_window,
                report_ok,
            )
            .unwrap();
            assert_eq!(
                Document::canonical(&fs::read(&repo.path).unwrap())
                    .map(|doc: Document| doc.version)
                    .unwrap(),
                VERSION
            );
        }
        let multiple = test_roster(&owner, &[&device, &SecretKey::generate()], &[], 11)
            .into_verified(during_window())
            .unwrap();
        let invalid = Document {
            version: 1,
            friends: vec![Approval {
                event: multiple,
                active: true,
            }],
        };
        fs::write(&repo.path, serde_json::to_vec(&invalid).unwrap()).unwrap();
        assert!(repo.load().is_err());
    }

    #[test]
    fn partial_removal_requires_fresh_approval_and_withdrawal_survives_replay() {
        let dir = tempfile::tempdir().unwrap();
        let repo = repository(dir.path());
        let owner = Keys::generate();
        let primary = SecretKey::generate();
        let linked = SecretKey::generate();
        let linked_id = peer_id_from_secret(&linked);
        let full = |revision| {
            repo.accept_with_clock(
                test_roster(&owner, &[&primary, &linked], &[], revision),
                during_window,
                report_ok,
            )
        };
        full(8).unwrap();
        let mut contacts = repo.load().unwrap();
        assert_eq!(contacts.len(), 2);
        contacts.retain(|c| c.peer_id() != &linked_id);
        repo.replace(&contacts).unwrap();
        assert!(full(8).is_err());
        assert_eq!(repo.load().unwrap(), contacts);
        let failed = repo.accept_with_clock(
            test_roster(&owner, &[&primary, &linked, &SecretKey::generate()], &[], 9),
            during_window,
            |updated, restored| {
                assert_eq!(updated.revision(), 9);
                assert_eq!(updated.peers().len(), 3);
                assert_eq!(restored, std::slice::from_ref(&linked_id));
                anyhow::bail!("approval output failed")
            },
        );
        assert_eq!(failed.unwrap_err().to_string(), "approval output failed");
        assert_eq!(repo.load().unwrap(), contacts);
        full(9).unwrap();
        assert_eq!(repo.load().unwrap().len(), 2);
        repo.accept_with_clock(
            test_roster(&owner, &[&primary], std::slice::from_ref(&linked_id), 10),
            during_window,
            report_ok,
        )
        .unwrap();
        assert!(full(9).is_err());
        assert!(full(11).is_err());
        assert_eq!(repo.load().unwrap(), contacts);
    }

    #[test]
    fn local_selections_must_be_an_ordered_subset_of_verified_devices() {
        let dir = tempfile::tempdir().unwrap();
        let repo = repository(dir.path());
        let primary = SecretKey::generate();
        let secondary = SecretKey::generate();
        repo.accept_with_clock(
            test_roster(&Keys::generate(), &[&primary, &secondary], &[], 12),
            during_window,
            report_ok,
        )
        .unwrap();
        let mut document = repo.document().unwrap();
        let a = peer_id_from_secret(&primary);
        let b = peer_id_from_secret(&secondary);
        for invalid in [
            vec![a.clone(), a.clone()],
            vec![b, a],
            vec![peer_id_from_secret(&SecretKey::generate())],
        ] {
            document.friends[0].active = invalid;
            fs::write(&repo.path, serde_json::to_vec(&document).unwrap()).unwrap();
            assert!(repo.load().is_err());
        }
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
        for expired_before_report in [true, false] {
            let invitation = event.clone().confirm(account, during_window()).unwrap();
            let now = std::cell::Cell::new(if expired_before_report {
                expiry
            } else {
                during_window()
            });
            let result = repo.accept_with_clock(
                invitation,
                || now.get(),
                |_, restored| {
                    assert!(!expired_before_report);
                    assert!(restored.is_empty());
                    now.set(expiry);
                    Ok(())
                },
            );
            assert!(result.unwrap_err().to_string().contains("expired"));
            assert!(!repo.path.exists());
        }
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
            repo.accept_with_clock(
                test_invitation(&alice, &device, revision),
                during_window,
                report_ok,
            )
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
            report_ok,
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
        repo.accept_with_clock(
            test_invitation(&alice, &device, 2),
            during_window,
            report_ok,
        )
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
            assert!(
                repo.accept_with_clock(bad, during_window, report_ok)
                    .is_err()
            );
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
            report_ok,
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
            br#"{"version":3,"friends":[]}"#.to_vec(),
            br#"{"version":1,"friends":[],"unknown":true}"#.to_vec(),
            vec![b' '; usize::try_from(MAX_BYTES).unwrap() + 1],
        ] {
            fs::write(&repo.path, corrupt).unwrap();
            assert!(repo.load().is_err());
        }
    }
}
