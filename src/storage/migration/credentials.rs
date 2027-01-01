//! Owner credentials are read only after classifying the role. Pending and
//! linked profiles require the original device but never access a local signer.
//! Only a first unpinned launch may generate missing keys. Existing credentials
//! must survive each retry and each new key must be read back before adoption.

use super::{MARKER, ROSTER, read, regular};
use crate::{
    domain::identity::AccountId,
    invitation::{VerifiedInvitation, request::Request},
    network::identity::{generate_secret, peer_id_from_secret, restore_secret},
    storage::{
        DeviceKeyStore, StorageProfile,
        account::{Authority, Identity},
        keyring,
        sqlite::{LocalIdentity, Repository, Role},
    },
};
use anyhow::{Context, Result, anyhow, ensure};
use nostr::key::{Keys, SecretKey};
use std::path::Path;
use zeroize::Zeroizing;

type Secret = Zeroizing<[u8; 32]>;

pub(in crate::storage) struct Credentials {
    pub(super) device: Box<dyn DeviceKeyStore>,
    pub(super) owner: OwnerStore,
}

pub(super) enum OwnerStore {
    Development,
    Keychain,
    #[cfg(test)]
    Memory(std::cell::RefCell<Option<Secret>>),
}

impl OwnerStore {
    fn load(&self, device: &Secret) -> Result<Option<Keys>> {
        let bytes = match self {
            Self::Development => return Ok(Some(development_keys(device)?)),
            Self::Keychain => keyring::read_secret(&keyring::account_entry()?)
                .context("could not read Nostr account from OS keychain")?,
            #[cfg(test)]
            Self::Memory(cell) => cell.borrow().clone(),
        };
        bytes.map(|value| restore(&value)).transpose()
    }

    pub(super) fn save(&self, keys: &Keys) -> Result<()> {
        let secret = Zeroizing::new(keys.secret_key().to_secret_bytes());
        match self {
            Self::Development => unreachable!("development never saves account keys"),
            Self::Keychain => keyring::account_entry()?
                .set_secret(secret.as_ref())
                .context("could not save Nostr account in OS keychain"),
            #[cfg(test)]
            Self::Memory(cell) => {
                #[cfg(test)]
                super::checkpoint("save-owner")?;
                *cell.borrow_mut() = Some(secret);
                Ok(())
            }
        }
    }
}

pub(in crate::storage) struct Session {
    pub(in crate::storage) repository: Repository,
    pub(in crate::storage) local: LocalIdentity,
    pub(in crate::storage) device: Secret,
    pub(super) created: bool,
    keys: Option<Keys>,
}

impl Session {
    pub(in crate::storage) fn active(self) -> Result<(Identity, Repository)> {
        let identity = Identity::verified(&self.local, self.device, self.created, self.keys)?;
        Ok((identity, self.repository))
    }
}

impl Identity {
    pub(in crate::storage) fn verified(
        local: &LocalIdentity,
        device: Secret,
        created: bool,
        keys: Option<Keys>,
    ) -> Result<Self> {
        let authority = match local.role() {
            Role::Pending(_) => return Err(crate::storage::account::PendingLink.into()),
            Role::Linked(json) => Authority::Linked(Box::new(VerifiedInvitation::parse(json)?)),
            Role::Owner(proof) => Authority::Owner {
                keys: keys.expect("verified owner signer"),
                roster: proof
                    .as_deref()
                    .map(VerifiedInvitation::parse)
                    .transpose()?
                    .map(Box::new),
            },
        };
        Ok(Self {
            device,
            created,
            account_id: local.account(),
            authority,
        })
    }
}

pub(super) struct Plan {
    pub(super) local: LocalIdentity,
    pub(super) new_device: Option<Secret>,
    pub(super) new_owner: Option<Keys>,
}

const LINKED: &str = "linked-v1\n";
const PENDING: &str = "pending-v1\n";

impl Credentials {
    pub(in crate::storage) fn new(profile: StorageProfile, directory: &Path) -> Result<Self> {
        let owner = match profile {
            StorageProfile::DevFile => {
                regular(&directory.join("device.key"), true)?;
                OwnerStore::Development
            }
            StorageProfile::Keychain => OwnerStore::Keychain,
        };
        Ok(Self {
            device: profile.device_key_store(directory)?,
            owner,
        })
    }

    pub(in crate::storage) fn verify(
        &self,
        local: &LocalIdentity,
    ) -> Result<(Secret, Option<Keys>)> {
        self.verified_keys(local)
            .context(crate::storage::Recovery::Credentials)
    }

    fn verified_keys(&self, local: &LocalIdentity) -> Result<(Secret, Option<Keys>)> {
        let device = self
            .device
            .load()?
            .context("missing device key for the pinned Nostr account")?;
        let secret = restore_secret(device.as_ref())?;
        ensure!(
            peer_id_from_secret(&secret) == *local.peer(),
            "device key does not match the saved endpoint"
        );
        let keys = match local.role() {
            Role::Owner(_) => {
                let keys = self
                    .owner
                    .load(&device)?
                    .context("missing Nostr account secret in OS keychain")?;
                ensure!(
                    AccountId::from_public_key(keys.public_key())? == local.account(),
                    "Nostr account secret does not match the saved account"
                );
                Some(keys)
            }
            Role::Pending(request) => {
                ensure!(
                    &Request::create(local.account(), &secret)? == request,
                    "pending request does not match owner or local device"
                );
                None
            }
            Role::Linked(_) => None,
        };
        Ok((device, keys))
    }

    pub(in crate::storage) fn session(&self, mut repository: Repository) -> Result<Session> {
        let local = repository.load()?.local;
        let (device, keys) = self.verify(&local)?;
        Ok(Session {
            repository,
            local,
            device,
            created: false,
            keys,
        })
    }

    pub(super) fn plan(&self, directory: &Path) -> Result<Plan> {
        let marker = read(directory, MARKER)?;
        let roster = read(directory, ROSTER).context(crate::storage::ProfileIssue::LegacyRoster)?;
        let friends = regular(&directory.join("friends.json"), false)?;
        ensure!(
            marker.is_some() || (!friends && roster.is_none()),
            "missing account.npub with existing signed contact history or owner roster"
        );
        let existing = self.device.load()?;
        let created = existing.is_none();
        ensure!(
            !created || (marker.is_none() && !regular(&directory.join("contacts.toml"), false)?),
            "missing device key for the pinned Nostr account or existing contacts"
        );
        let device = existing.unwrap_or_else(|| Zeroizing::new(generate_secret().to_bytes()));
        let secret = restore_secret(device.as_ref())?;
        let peer = peer_id_from_secret(&secret);
        let mut new_owner = None;
        let (account, role) = match marker.as_deref() {
            Some(text) if text.starts_with(PENDING) => {
                ensure!(
                    !friends && roster.is_none(),
                    "pending profile has signed history"
                );
                let request = &text[PENDING.len()..];
                let owner = Request::read(request.as_bytes(), &peer)?.owner();
                (owner, Role::Pending(request.to_owned()))
            }
            Some(text) if text.starts_with(LINKED) => {
                ensure!(
                    roster.is_none(),
                    "linked profile has conflicting owner roster"
                );
                let json = &text[LINKED.len()..];
                (
                    VerifiedInvitation::parse(json)?.account(),
                    Role::Linked(json.to_owned()),
                )
            }
            pin => {
                let expected = pin
                    .map(AccountId::parse_npub)
                    .transpose()
                    .context("invalid account.npub")?;
                let keys = match self.owner.load(&device)? {
                    Some(keys) => {
                        ensure!(
                            !created || matches!(self.owner, OwnerStore::Development),
                            "missing device key with existing account credential"
                        );
                        keys
                    }
                    None => {
                        ensure!(
                            expected.is_none(),
                            "missing Nostr account secret in OS keychain"
                        );
                        let keys = Keys::generate();
                        new_owner = Some(keys.clone());
                        keys
                    }
                };
                let account = AccountId::from_public_key(keys.public_key())?;
                ensure!(
                    expected.is_none_or(|id| id == account),
                    "Nostr account secret does not match the saved account"
                );
                if let Some(json) = &roster {
                    VerifiedInvitation::parse(json)
                        .and_then(|event| event.verify_owner(account, &secret))
                        .context(crate::storage::ProfileIssue::LegacyRoster)?;
                }
                (account, Role::Owner(roster))
            }
        };
        Ok(Plan {
            local: LocalIdentity::new(account, peer, role)?,
            new_device: created.then_some(device),
            new_owner,
        })
    }
}

fn restore(bytes: &[u8; 32]) -> Result<Keys> {
    SecretKey::from_slice(bytes)
        .map(Keys::new)
        .map_err(|_| anyhow!("invalid Nostr account secret"))
}

pub(super) fn development_keys(device: &[u8; 32]) -> Result<Keys> {
    let mut bytes = Zeroizing::new([0; 32]);
    hkdf::Hkdf::<sha2::Sha256>::new(None, device)
        .expand(b"rathole/dev/nostr-account/v1", bytes.as_mut())
        .expect("32 bytes fit the HKDF-SHA256 output limit");
    restore(&bytes)
}
