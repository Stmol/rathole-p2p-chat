//! Return verified credentials only to local application orchestration.

use anyhow::{Context, Result, anyhow, ensure};
use nostr::key::{Keys, SecretKey};
use std::{
    fs::File,
    io::{ErrorKind, Read, Write},
    path::Path,
};
use tempfile::NamedTempFile;
use zeroize::Zeroizing;

use super::{
    ContactRepository, StorageProfile, TomlContactRepository, keyring, sync_public_parent,
    write_public,
};
use crate::{
    domain::identity::{AccountId, PeerId},
    invitation::{ConfirmedInvitation, MAX_EVENT_BYTES, VerifiedInvitation, request::Request},
    network::identity::{generate_secret, peer_id_from_secret, restore_secret},
};

pub(crate) const MARKER: &str = "account.npub";
pub(crate) const ROSTER: &str = "roster.json";
const LINKED_PREFIX: &str = "linked-v1\n";
const PENDING_PREFIX: &str = "pending-v1\n";

pub(crate) enum Authority {
    Owner {
        keys: Keys,
        roster: Option<Box<VerifiedInvitation>>,
    },
    Linked(Box<VerifiedInvitation>),
}

impl Authority {
    pub(crate) fn signer(&self) -> Result<&Keys> {
        match self {
            Self::Owner { keys, .. } => Ok(keys),
            Self::Linked(_) => anyhow::bail!("linked devices cannot sign account rosters"),
        }
    }

    pub(crate) fn roster(&self) -> Option<&VerifiedInvitation> {
        match self {
            Self::Owner { roster, .. } => roster.as_deref(),
            Self::Linked(event) => Some(event),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Marker {
    Owner(AccountId),
    Pending(String),
    Linked(Box<VerifiedInvitation>),
}

pub(crate) struct Identity {
    pub device: Zeroizing<[u8; 32]>,
    pub created: bool,
    pub account_id: AccountId,
    pub authority: Authority,
}

fn has_signed_state(directory: &Path) -> Result<bool> {
    Ok(directory.join(ROSTER).try_exists()? || directory.join("friends.json").try_exists()?)
}

fn clean_profile(directory: &Path) -> Result<()> {
    ensure!(
        !has_signed_state(directory)?,
        "profile has signed roster or contact history; use a clean profile"
    );
    ensure!(
        TomlContactRepository::new(directory.join("contacts.toml"))
            .load()?
            .is_empty(),
        "cannot link a profile with existing contacts"
    );
    Ok(())
}

fn identity_lock(directory: &Path) -> Result<File> {
    let lock = super::open_lock(directory, "identity.lock")?;
    lock.lock().context("could not lock local identity")?;
    Ok(lock)
}

fn existing_device(profile: StorageProfile, directory: &Path) -> Result<Zeroizing<[u8; 32]>> {
    profile
        .device_key_store(directory)?
        .load()?
        .context("missing device key for the pinned Nostr account")
}

fn verify_pending(request: &str, owner: AccountId, device: &iroh::SecretKey) -> Result<()> {
    // The exact canonical request includes deterministic Ed25519 consent.
    ensure!(
        Request::create(owner, device)? == request,
        "pending request does not match owner or local device"
    );
    Ok(())
}

/// Persist consent before releasing it. After a lost response only that
/// exact owner and device can reproduce the request.
pub(crate) fn request(
    profile: StorageProfile,
    directory: &Path,
    owner: AccountId,
) -> Result<(PeerId, String)> {
    let _lock = identity_lock(directory)?;
    let marker = directory.join(MARKER);
    clean_profile(directory)?;
    let pin = read_marker(&marker)?;
    match pin {
        Some(Marker::Pending(request)) => {
            let device = restore_secret(existing_device(profile, directory)?.as_ref())?;
            verify_pending(&request, owner, &device)?;
            sync_public_parent(&marker)?;
            Ok((peer_id_from_secret(&device), request))
        }
        Some(Marker::Linked(_)) => anyhow::bail!("profile already linked"),
        None | Some(Marker::Owner(_)) => {
            let identity = bootstrap_locked(profile, directory, pin, || {
                Zeroizing::new(generate_secret().to_bytes())
            })?;
            ensure!(
                identity.account_id != owner,
                "cannot request a link to this profile's own account"
            );
            let device = restore_secret(identity.device.as_ref())?;
            let request = Request::create(owner, &device)?;
            write_public(&marker, format!("{PENDING_PREFIX}{request}").as_bytes())
                .context("could not pin pending request")?;
            Ok((peer_id_from_secret(&device), request))
        }
    }
}

fn verify_secondary(invitation: &VerifiedInvitation, device: &[u8]) -> Result<()> {
    let peer = peer_id_from_secret(&restore_secret(device)?);
    ensure!(
        invitation.peers()[1..].contains(&peer),
        "roster does not authorise this secondary device"
    );
    Ok(())
}

/// One marker replacement commits the account role. The caller also holds
/// the profile lock, preventing contact changes during this transition.
pub(crate) fn link(
    profile: StorageProfile,
    directory: &Path,
    invitation: ConfirmedInvitation,
) -> Result<()> {
    let _lock = identity_lock(directory)?;
    let marker = directory.join(MARKER);
    let previous = read_marker(&marker)?;
    ensure!(
        matches!(previous, Some(Marker::Pending(_) | Marker::Linked(_))),
        "run devices request on this device before linking"
    );
    if matches!(previous, Some(Marker::Pending(_))) {
        clean_profile(directory)?;
    }
    ensure!(
        !directory.join(ROSTER).try_exists()?,
        "linked profile has conflicting owner roster"
    );
    let device = existing_device(profile, directory)?;
    let event = invitation.into_verified(nostr::types::Timestamp::now())?;
    verify_secondary(&event, device.as_ref())?;
    match previous {
        Some(Marker::Pending(request)) => {
            verify_pending(&request, event.account(), &restore_secret(device.as_ref())?)?;
        }
        Some(Marker::Linked(prior)) => {
            verify_secondary(&prior, device.as_ref())?;
            if prior.event_id() == event.event_id() {
                return sync_public_parent(&marker);
            }
            event.ensure_successor(&prior)?;
        }
        _ => unreachable!("only pending and linked markers can transition"),
    }
    write_public(
        &marker,
        format!("{LINKED_PREFIX}{}", event.json()).as_bytes(),
    )
    .context("could not save linked account marker")
}

/// Serialise both credentials and their public pin. A process interrupted
/// after saving a key can resume without generating another one.
pub(crate) fn bootstrap(
    profile: StorageProfile,
    directory: &Path,
    create_device: impl FnOnce() -> Zeroizing<[u8; 32]>,
) -> Result<Identity> {
    let _lock = identity_lock(directory)?;
    let pin = read_marker(&directory.join(MARKER)).context("could not read account.npub")?;
    bootstrap_locked(profile, directory, pin, create_device)
}

fn bootstrap_locked(
    profile: StorageProfile,
    directory: &Path,
    pin: Option<Marker>,
    create_device: impl FnOnce() -> Zeroizing<[u8; 32]>,
) -> Result<Identity> {
    let marker = directory.join(MARKER);
    if pin.is_none() {
        ensure!(
            !has_signed_state(directory)?,
            "missing account.npub with existing signed contact history or owner roster"
        );
    }
    let store = profile.device_key_store(directory)?;
    let existing = store.load()?;
    let created = existing.is_none();
    let device = match existing {
        Some(device) => device,
        None => {
            ensure!(
                pin.is_none(),
                "missing device key for the pinned Nostr account"
            );
            let device = create_device();
            store.save(&device)?;
            device
        }
    };
    let pinned = match pin {
        Some(Marker::Pending(_)) => anyhow::bail!(
            "device link pending; repeat devices request for the same owner or complete devices link. If declined, use a fresh device identity"
        ),
        Some(Marker::Linked(event)) => {
            ensure!(
                !directory.join(ROSTER).try_exists()?,
                "linked profile has conflicting owner roster"
            );
            verify_secondary(&event, device.as_ref())?;
            return Ok(Identity {
                device,
                created,
                account_id: event.account(),
                authority: Authority::Linked(event),
            });
        }
        Some(Marker::Owner(id)) => Some(id),
        None => None,
    };
    let keys = match profile {
        StorageProfile::DevFile => development_keys(&device)?,
        StorageProfile::Keychain => {
            let entry = keyring::account_entry()?;
            let stored = keyring::read_secret(&entry)
                .context("could not read Nostr account from OS keychain")?;
            keychain_keys(stored, pinned, |bytes| {
                entry
                    .set_secret(bytes)
                    .context("could not save Nostr account in OS keychain")
            })?
        }
    };
    let account_id = verify_or_pin(directory, &marker, pinned, &keys)
        .context("could not verify or store account.npub")?;
    let roster = read_owner_roster(directory, account_id, &device)?;
    Ok(Identity {
        device,
        created,
        account_id,
        authority: Authority::Owner { keys, roster },
    })
}

fn keychain_keys(
    stored: Option<Zeroizing<[u8; 32]>>,
    pinned: Option<AccountId>,
    save: impl FnOnce(&[u8; 32]) -> Result<()>,
) -> Result<Keys> {
    if let Some(bytes) = stored {
        return restore(&bytes);
    }
    ensure!(
        pinned.is_none(),
        "missing Nostr account secret in OS keychain"
    );
    let keys = Keys::generate();
    let bytes = Zeroizing::new(keys.secret_key().to_secret_bytes());
    save(&bytes)?;
    Ok(keys)
}

fn read_optional(path: &Path, limit: usize) -> Result<Option<String>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let mut text = String::new();
    file.take((limit + 1) as u64).read_to_string(&mut text)?;
    ensure!(
        text.len() <= limit,
        "{} exceeds {limit} bytes",
        path.display()
    );
    Ok(Some(text))
}

fn read_owner_roster(
    directory: &Path,
    account: AccountId,
    device: &[u8; 32],
) -> Result<Option<Box<VerifiedInvitation>>> {
    let Some(json) = read_optional(&directory.join(ROSTER), MAX_EVENT_BYTES)
        .context("could not read roster.json")?
    else {
        return Ok(None);
    };
    // Import expiry never invalidates local revision and withdrawal history.
    let roster = VerifiedInvitation::parse(&json).context("invalid roster.json")?;
    roster
        .verify_owner(account, &restore_secret(device)?)
        .context("invalid roster.json")?;
    Ok(Some(Box::new(roster)))
}

fn read_marker(path: &Path) -> Result<Option<Marker>> {
    let Some(text) = read_optional(path, LINKED_PREFIX.len() + MAX_EVENT_BYTES)? else {
        return Ok(None);
    };
    if let Some(json) = text.strip_prefix(LINKED_PREFIX) {
        return Ok(Some(Marker::Linked(Box::new(VerifiedInvitation::parse(
            json,
        )?))));
    }
    if let Some(request) = text.strip_prefix(PENDING_PREFIX) {
        return Ok(Some(Marker::Pending(request.to_owned())));
    }
    AccountId::parse_npub(&text).map(Marker::Owner).map(Some)
}

fn verify_or_pin(
    directory: &Path,
    path: &Path,
    pinned: Option<AccountId>,
    keys: &Keys,
) -> Result<AccountId> {
    let account_id = AccountId::from_public_key(keys.public_key())?;
    if let Some(expected) = pinned {
        ensure!(
            account_id == expected,
            "Nostr account secret does not match the saved account"
        );
    } else {
        let mut file = NamedTempFile::new_in(directory)?;
        file.write_all(account_id.npub().as_bytes())?;
        file.as_file().sync_all()?;
        file.persist_noclobber(path).map_err(|error| error.error)?;
        #[cfg(unix)]
        File::open(directory)?.sync_all()?;
    }
    Ok(account_id)
}

fn restore(bytes: &[u8; 32]) -> Result<Keys> {
    SecretKey::from_slice(bytes)
        .map(Keys::new)
        .map_err(|_| anyhow!("invalid Nostr account secret"))
}

/// Only the development profile shares a root of trust with its device key.
fn development_keys(device: &[u8; 32]) -> Result<Keys> {
    let mut bytes = Zeroizing::new([0; 32]);
    hkdf::Hkdf::<sha2::Sha256>::new(None, device)
        .expand(b"rathole/dev/nostr-account/v1", bytes.as_mut())
        .expect("32 bytes fit the HKDF-SHA256 output limit");
    restore(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nostr::types::Timestamp;
    use std::fs;

    #[test]
    fn owner_bootstrap_checks_both_credentials_even_after_import_expiry() {
        let directory = tempfile::tempdir().unwrap();
        let launch = || {
            bootstrap(StorageProfile::DevFile, directory.path(), || {
                Zeroizing::new(generate_secret().to_bytes())
            })
        };
        let local = launch().unwrap();
        assert!(local.authority.roster().is_none());
        let signer = local.authority.signer().unwrap();
        let primary = restore_secret(local.device.as_ref()).unwrap();
        let path = directory.path().join(ROSTER);
        let issued = Timestamp::from_secs(100);
        for event in [
            VerifiedInvitation::issue(&Keys::generate(), &primary, issued).unwrap(),
            VerifiedInvitation::issue(signer, &generate_secret(), issued).unwrap(),
        ] {
            fs::write(&path, event.json()).unwrap();
            let error = launch().err().unwrap();
            assert!(format!("{error:#}").contains("does not match local account and device"));
            assert_eq!(fs::read_to_string(&path).unwrap(), event.json());
        }
        let event = VerifiedInvitation::issue(signer, &primary, issued).unwrap();
        assert!(event.check_window(Timestamp::now()).is_err());
        fs::write(&path, event.json()).unwrap();
        assert_eq!(launch().unwrap().authority.roster(), Some(&event));
    }

    #[test]
    fn interrupted_keychain_creation_reuses_secret_and_pin_prevents_replacement() {
        let directory = tempfile::tempdir().unwrap();
        let marker = directory.path().join("account.npub");
        let mut saved = None;
        let first = keychain_keys(None, None, |bytes| {
            saved = Some(Zeroizing::new(*bytes));
            Ok(())
        })
        .unwrap();
        let next = keychain_keys(saved, None, |_| panic!("unexpected replacement")).unwrap();
        assert_eq!(first.public_key(), next.public_key());
        let id = verify_or_pin(directory.path(), &marker, None, &next).unwrap();
        let pin = read_marker(&marker).unwrap();
        assert_eq!(pin, Some(Marker::Owner(id)));
        assert!(keychain_keys(None, Some(id), |_| panic!("unexpected replacement")).is_err());
        assert!(verify_or_pin(directory.path(), &marker, Some(id), &Keys::generate()).is_err());
        assert_eq!(read_marker(&marker).unwrap(), pin);
        assert!(keychain_keys(None, None, |_| anyhow::bail!("denied")).is_err());
    }

    #[test]
    fn existing_dev_device_is_preserved_and_inconsistent_state_fails_closed() {
        let directory = tempfile::tempdir().unwrap();
        let device = directory.path().join("device.key");
        let marker = directory.path().join("account.npub");
        let launch = || {
            bootstrap(StorageProfile::DevFile, directory.path(), || {
                panic!("unexpected device creation")
            })
        };
        let store = StorageProfile::DevFile
            .device_key_store(directory.path())
            .unwrap();
        store.save(&Zeroizing::new([3; 32])).unwrap();
        let first = launch().unwrap();
        assert!(!first.created);
        assert_eq!(launch().unwrap().account_id, first.account_id);
        fs::remove_file(&device).unwrap();
        store.save(&Zeroizing::new([4; 32])).unwrap();
        assert!(launch().is_err());
        fs::remove_file(&device).unwrap();
        assert!(launch().is_err());
        assert_eq!(
            read_marker(&marker).unwrap(),
            Some(Marker::Owner(first.account_id))
        );
        for invalid in [
            "",
            "npub1",
            "private material",
            &format!("{}x", first.account_id.npub()),
        ] {
            fs::write(&marker, invalid).unwrap();
            let error = launch().err().unwrap();
            assert!(!format!("{error:#}").contains("private material"));
            assert_eq!(fs::read_to_string(&marker).unwrap(), invalid);
        }
    }

    #[test]
    fn development_account_is_stable_and_separate_from_device_key() {
        let id =
            AccountId::from_public_key(development_keys(&[1; 32]).unwrap().public_key()).unwrap();
        assert_ne!(
            id,
            AccountId::from_public_key(restore(&[1; 32]).unwrap().public_key()).unwrap()
        );
        assert_eq!(
            id.npub(),
            "npub1uy8jwk0rr09dmnx3p5fnx7ggkq0ks59kh83j0nl4zlgzkq7uz8fs08laer"
        );
    }
}
