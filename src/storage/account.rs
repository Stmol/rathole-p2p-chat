//! Account credentials stay inside the local profile bootstrap.

use anyhow::{Context, Result, anyhow, ensure};
use nostr::key::{Keys, SecretKey};
use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    path::Path,
};
use tempfile::NamedTempFile;
use zeroize::Zeroizing;

use super::{StorageProfile, keyring};
use crate::domain::identity::AccountId;

pub(crate) struct Identity {
    pub device: Zeroizing<[u8; 32]>,
    pub created: bool,
    pub account_id: AccountId,
}

/// Serialise both credentials and their public pin. A process interrupted
/// after saving a key can resume without generating another one.
pub(crate) fn bootstrap(
    profile: StorageProfile,
    directory: &Path,
    create_device: impl FnOnce() -> Zeroizing<[u8; 32]>,
) -> Result<Identity> {
    fs::create_dir_all(directory).context("could not create identity directory")?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(directory.join("identity.lock"))
        .context("could not open identity lock")?;
    lock.lock().context("could not lock local identity")?;
    let marker = directory.join("account.npub");
    let pinned = read_marker(&marker).context("could not read account.npub")?;
    let store = profile.device_key_store(directory)?;
    let existing = store.load()?;
    let created = existing.is_none();
    let device = match existing {
        Some(device) => device,
        None => {
            ensure!(
                pinned.is_none(),
                "missing device key for the pinned Nostr account"
            );
            let device = create_device();
            store.save(&device)?;
            device
        }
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
    Ok(Identity {
        device,
        created,
        account_id,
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

fn read_marker(path: &Path) -> Result<Option<AccountId>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let mut text = String::new();
    file.take((AccountId::NPUB_LEN + 1) as u64)
        .read_to_string(&mut text)?;
    AccountId::parse_npub(&text).map(Some)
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
        assert_eq!(pin, Some(id));
        assert!(keychain_keys(None, pin, |_| panic!("unexpected replacement")).is_err());
        assert!(verify_or_pin(directory.path(), &marker, pin, &Keys::generate()).is_err());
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
        assert_eq!(read_marker(&marker).unwrap(), Some(first.account_id));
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
