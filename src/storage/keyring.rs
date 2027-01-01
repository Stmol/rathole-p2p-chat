//! Separate OS credential entries for the transport and account secrets.

use anyhow::{Context, Result};
use keyring::v1::Entry;
use zeroize::Zeroizing;

const SERVICE: &str = "org.rathole.Rathole";

pub(super) fn account_entry() -> Result<Entry> {
    Entry::new(SERVICE, "nostr-account-secret")
        .context("could not open Nostr account keychain entry")
}

pub(super) fn read_secret(entry: &Entry) -> Result<Option<Zeroizing<[u8; 32]>>> {
    match entry.get_secret() {
        Ok(value) => {
            let value = Zeroizing::new(value);
            let bytes = value
                .as_slice()
                .try_into()
                .map_err(|_| anyhow::anyhow!("invalid keychain secret length"))?;
            Ok(Some(Zeroizing::new(bytes)))
        }
        Err(keyring::v1::Error::NoEntry) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// Backend contract for loading and saving the local Iroh device secret.
///
/// Implementations return zeroizing buffers on load and accept zeroizing input
/// on save so callers have an explicit lifecycle for secret material.
pub trait DeviceKeyStore {
    /// Loads the stored secret, returning `None` when no identity exists yet.
    fn load(&self) -> Result<Option<Zeroizing<[u8; 32]>>>;
    /// Stores a new secret without exposing it through a string representation.
    fn save(&self, secret: &Zeroizing<[u8; 32]>) -> Result<()>;
}

/// `keyring` implementation backed by the OS credential service.
pub struct KeyringDeviceKeyStore {
    /// Keychain entry used for the Rathole device identity.
    entry: Entry,
}

impl KeyringDeviceKeyStore {
    /// Opens the stable Rathole keychain entry.
    pub fn new() -> Result<Self> {
        Ok(Self {
            entry: Entry::new(SERVICE, "iroh-device-secret")?,
        })
    }
}

impl DeviceKeyStore for KeyringDeviceKeyStore {
    /// Loads and validates the keychain secret, treating a missing entry as
    /// first-run state.
    fn load(&self) -> Result<Option<Zeroizing<[u8; 32]>>> {
        read_secret(&self.entry)
            .context("could not read the Rathole device key from the OS keychain")
    }

    /// Writes the device secret to the operating-system keychain.
    fn save(&self, secret: &Zeroizing<[u8; 32]>) -> Result<()> {
        self.entry
            .set_secret(secret.as_ref())
            .context("could not save the Rathole device key in the OS keychain")
    }
}
