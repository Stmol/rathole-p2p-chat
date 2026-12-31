//! Development file-backed device-secret storage.
//!
//! This backend exists for the documented development profile and tests. It
//! validates the exact Iroh secret length, creates the file atomically without
//! overwriting an existing identity, and applies owner-only permissions where
//! the platform exposes Unix mode bits.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use tempfile::NamedTempFile;
use zeroize::Zeroizing;

use super::keyring::DeviceKeyStore;

pub struct FileDeviceKeyStore {
    /// Exact path of the file holding the serialized 32-byte device secret.
    path: PathBuf,
}

impl FileDeviceKeyStore {
    /// Creates a file-backed key store for `path`.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Returns the configured key-file path.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl DeviceKeyStore for FileDeviceKeyStore {
    /// Loads a key, returning `None` while the file does not exist yet.
    ///
    /// An existing file must contain exactly 32 bytes; a malformed length is
    /// rejected instead of being truncated or padded.
    fn load(&self) -> Result<Option<Zeroizing<[u8; 32]>>> {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(error).with_context(|| {
                    format!(
                        "could not read the Rathole device key file {}",
                        self.path.display()
                    )
                });
            }
        };

        if bytes.len() != 32 {
            anyhow::bail!(
                "Rathole device key file {} must contain exactly 32 bytes",
                self.path.display()
            );
        }

        let bytes: [u8; 32] = bytes
            .try_into()
            .expect("device key length was validated before conversion");
        Ok(Some(Zeroizing::new(bytes)))
    }

    /// Creates the key file with private permissions and refuses replacement.
    ///
    /// The secret is written to a temporary file in the target directory and
    /// persisted with `persist_noclobber`, so a second bootstrap cannot replace
    /// an established local identity.
    fn save(&self, secret: &Zeroizing<[u8; 32]>) -> Result<()> {
        let parent = self
            .path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent).with_context(|| {
            format!(
                "could not create the Rathole device key directory {}",
                parent.display()
            )
        })?;

        let mut temporary = NamedTempFile::new_in(parent).with_context(|| {
            format!(
                "could not create a temporary Rathole device key file in {}",
                parent.display()
            )
        })?;
        set_private_permissions(temporary.path())?;
        temporary
            .write_all(secret.as_ref())
            .context("could not write the Rathole device key file")?;
        temporary
            .as_file()
            .sync_all()
            .context("could not sync the temporary Rathole device key file")?;
        temporary
            .persist_noclobber(&self.path)
            .map_err(|error| error.error)
            .with_context(|| {
                format!(
                    "could not persist the Rathole device key file {}",
                    self.path.display()
                )
            })?;
        #[cfg(unix)]
        fs::File::open(parent)
            .and_then(|directory| directory.sync_all())
            .with_context(|| {
                format!(
                    "could not sync the Rathole device key directory {}",
                    parent.display()
                )
            })?;
        Ok(())
    }
}

/// Applies owner-only permissions where the platform exposes Unix mode bits.
/// Other platforms keep their platform-specific default.
fn set_private_permissions(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
    }

    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secret(byte: u8) -> Zeroizing<[u8; 32]> {
        Zeroizing::new([byte; 32])
    }

    #[test]
    fn missing_file_loads_as_none() {
        let directory = tempfile::tempdir().unwrap();
        let store = FileDeviceKeyStore::new(directory.path().join("device.key"));

        assert!(store.load().unwrap().is_none());
    }

    #[test]
    fn save_and_load_round_trip_preserves_the_secret() {
        let directory = tempfile::tempdir().unwrap();
        let store = FileDeviceKeyStore::new(directory.path().join("device.key"));
        let expected = secret(7);

        store.save(&expected).unwrap();
        let actual = store.load().unwrap().unwrap();

        assert_eq!(actual.as_ref(), expected.as_ref());
    }

    #[test]
    fn wrong_length_file_is_rejected() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("device.key");
        fs::write(&path, [0_u8; 31]).unwrap();
        let store = FileDeviceKeyStore::new(path);

        assert!(store.load().is_err());
    }

    #[test]
    fn save_does_not_replace_an_existing_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("device.key");
        fs::write(&path, [1_u8; 32]).unwrap();
        let store = FileDeviceKeyStore::new(&path);

        let error = store.save(&secret(2)).unwrap_err();
        assert_eq!(
            error.downcast_ref::<std::io::Error>().unwrap().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(path).unwrap(), [1_u8; 32]);
    }

    #[cfg(unix)]
    #[test]
    fn save_uses_owner_only_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let directory = tempfile::tempdir().unwrap();
        let store = FileDeviceKeyStore::new(directory.path().join("device.key"));
        store.save(&secret(3)).unwrap();

        let mode = fs::metadata(store.path()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
}
