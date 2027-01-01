//! Persistence boundaries for device identity, contacts, and relay configuration.
//!
//! Profiles select credential storage. SQLite holds public identity and
//! permissions after adoption. Relay settings remain independent.

use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use directories::{BaseDirs, ProjectDirs};

pub(crate) mod account;
mod contacts_toml;
pub mod file;
pub(crate) mod friends;
pub mod keyring;
mod migration;
pub(crate) mod settings;
pub mod sqlite;
#[cfg(test)]
mod test_process;

pub use file::FileDeviceKeyStore;
pub use keyring::{DeviceKeyStore, KeyringDeviceKeyStore};

/// Environment variable selecting the device-key storage profile.
pub const STORAGE_PROFILE_ENV: &str = "RATHOLE_STORAGE_PROFILE";

/// Safe to display without the underlying path, key material or SQLite text.
#[derive(Debug, thiserror::Error)]
pub(crate) enum Recovery {
    #[error("Missing adopted rathole.db. Restore the verified current database while stopped.")]
    MissingDatabase,
    #[error(
        "Incomplete profile migration. Keep staging files and journals in place. Check migration progress while stopped."
    )]
    Incomplete,
    #[error(
        "Could not verify migration sources or backup. Check the original documents and backup before restarting."
    )]
    Sources,
    #[error("Check the original device and account credentials for this profile before retrying.")]
    Credentials,
    #[error(
        "Unsafe file type, ownership or permissions. Check the profile and settings paths while stopped."
    )]
    Permissions,
    #[error("Unsupported SQLite schema version {0}. Use a compatible client.")]
    Schema(i64),
}

/// Technical commands retain the affected path. Interactive recovery uses
/// the failing field or document alone, even for custom profile directories.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ProfileIssue {
    #[error("could not read or verify roster.json")]
    LegacyRoster,
    #[error("could not verify the stored owner roster")]
    OwnerRoster,
    #[error("duplicate contact peer ID in {}", .0.display())]
    DuplicateContact(PathBuf),
    #[error("missing settings {0:?} after initialization; restore verified settings while stopped")]
    MissingSettings(PathBuf),
}

/// Each newly created directory entry needs its own parent sync before a
/// document beneath it can be considered durable.
fn create_private_directory(directory: &Path) -> Result<()> {
    if directory.try_exists()? {
        anyhow::ensure!(directory.is_dir(), "expected a directory at {directory:?}");
        return Ok(());
    }
    if let Some(parent) = directory.parent().filter(|p| !p.as_os_str().is_empty()) {
        create_private_directory(parent)?;
    }
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.recursive(true).create(directory) {
        Ok(()) => sync_public_parent(directory),
        Err(error) => Err(error).with_context(|| format!("could not create {directory:?}")),
    }
}

fn open_lock(directory: &Path, name: &str) -> Result<File> {
    create_private_directory(directory)
        .with_context(|| format!("could not prepare profile directory {directory:?}"))?;
    migration::private_directory(directory, true)?;
    let path = directory.join(name);
    migration::regular(&path, false)?;
    let mut options = File::options();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits().cast_signed());
    }
    options
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
        .with_context(|| format!("could not open {name} in {directory:?}"))
}

/// Keep the lock alive through TUI shutdown or one complete offline mutation.
pub(crate) struct ProfileLock {
    _file: File,
    directory: PathBuf,
    database: std::sync::Mutex<()>,
}

impl ProfileLock {
    /// SQLite uses a rollback journal and zero busy timeout. Background
    /// readers of a live book must not overlap a writer's commit or recovery.
    /// Never wait for identity, credentials or network while holding this guard.
    pub(crate) fn database_access(&self) -> std::sync::MutexGuard<'_, ()> {
        self.database
            .lock()
            .expect("profile database access poisoned")
    }

    pub(crate) fn settings(&self, profile: StorageProfile) -> Result<settings::SettingsPaths> {
        settings::SettingsPaths::new(profile, &self.directory)
    }

    pub(crate) fn acquire(directory: &Path) -> Result<Self> {
        let file = open_lock(directory, "profile.lock")?;
        file.try_lock().with_context(|| {
            format!("cannot exclusively lock profile {directory:?} (close other Rathole sessions)")
        })?;
        Ok(Self {
            _file: file,
            directory: directory.to_owned(),
            database: std::sync::Mutex::new(()),
        })
    }
}

/// The replacement is visible, but may be lost after a crash. Live access
/// changes must still follow the visible document.
#[derive(Debug, thiserror::Error)]
#[error("public document replaced but parent sync failed: {0}")]
pub(crate) struct ParentSyncError(pub(crate) std::io::Error);

/// Replace a public document without exposing a partial write to a reader.
pub(crate) fn write_public(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("missing public document directory")?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)
        .with_context(|| format!("could not create temporary file in {parent:?}"))?;
    temporary
        .write_all(bytes)
        .context("could not write temporary public document")?;
    temporary
        .as_file()
        .sync_all()
        .context("could not sync temporary public document")?;
    temporary
        .persist(path)
        .map_err(|error| error.error)
        .with_context(|| format!("could not replace {path:?}"))?;
    sync_public_parent(path)
}

/// A retry can see a previous replacement even if its parent sync failed.
pub(crate) fn sync_public_parent(path: &Path) -> Result<()> {
    let parent = path.parent().context("missing public document directory")?;
    #[cfg(unix)]
    File::open(parent)
        .and_then(|directory| directory.sync_all())
        .map_err(ParentSyncError)?;
    #[cfg(not(unix))]
    let _ = parent;
    Ok(())
}

/// Storage policy selected during application bootstrap.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StorageProfile {
    /// Stores the device secret in the operating-system keychain.
    Keychain,
    /// Stores the device secret in the documented development file.
    DevFile,
}

impl StorageProfile {
    /// Parses the profile environment value, defaulting to the keychain.
    ///
    /// Only the explicit `dev` value selects file storage; every other unknown
    /// value is rejected so a deployment cannot silently use the fallback.
    pub fn from_env_value(value: Option<&str>) -> Result<Self> {
        match value.unwrap_or("keychain") {
            "keychain" => Ok(Self::Keychain),
            "dev" => Ok(Self::DevFile),
            _ => anyhow::bail!(
                "unsupported {STORAGE_PROFILE_ENV} value; expected `keychain` or `dev`"
            ),
        }
    }

    /// Resolves the application data directory for this profile.
    ///
    /// The keychain profile uses platform-specific application directories; the
    /// development profile uses `~/.config/rathole` as a predictable fixture root.
    pub fn data_dir(self) -> Result<PathBuf> {
        match self {
            Self::Keychain => app_data_dir(),
            Self::DevFile => {
                let base_dirs =
                    BaseDirs::new().context("could not determine the user home directory")?;
                Ok(dev_data_dir_from_home(base_dirs.home_dir()))
            }
        }
    }

    /// Creates the device-key backend associated with this profile.
    ///
    /// `data_dir` is used only by the file-backed profile; the keychain backend
    /// stores its value through the operating-system credential service.
    pub fn device_key_store(self, data_dir: &Path) -> Result<Box<dyn DeviceKeyStore>> {
        match self {
            Self::Keychain => Ok(Box::new(KeyringDeviceKeyStore::new()?)),
            Self::DevFile => Ok(Box::new(FileDeviceKeyStore::new(
                data_dir.join("device.key"),
            ))),
        }
    }
}

/// Builds the deterministic development data directory below a supplied home.
pub(crate) fn dev_data_dir_from_home(home_dir: &Path) -> PathBuf {
    home_dir.join(".config").join("rathole")
}

/// Resolves the platform-specific local application data directory.
pub fn app_data_dir() -> Result<PathBuf> {
    Ok(project_dirs()?.data_local_dir().to_owned())
}

fn project_dirs() -> Result<ProjectDirs> {
    ProjectDirs::from("org", "rathole", "Rathole")
        .context("could not determine the application directories")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_has_one_mutating_owner_until_drop() {
        let home = tempfile::tempdir().unwrap();
        let owner = ProfileLock::acquire(home.path()).unwrap();
        assert!(ProfileLock::acquire(home.path()).is_err());
        drop(owner);
        assert!(ProfileLock::acquire(home.path()).is_ok());
    }

    #[test]
    fn missing_profile_defaults_to_keychain() {
        assert_eq!(
            StorageProfile::from_env_value(None).unwrap(),
            StorageProfile::Keychain
        );
        assert_eq!(
            StorageProfile::from_env_value(Some("keychain")).unwrap(),
            StorageProfile::Keychain
        );
    }

    #[test]
    fn dev_profile_selects_file_storage() {
        assert_eq!(
            StorageProfile::from_env_value(Some("dev")).unwrap(),
            StorageProfile::DevFile
        );
    }

    #[test]
    fn dev_profile_uses_device_key_file_in_the_selected_data_dir() {
        let directory = tempfile::tempdir().unwrap();
        let store = StorageProfile::DevFile
            .device_key_store(directory.path())
            .unwrap();
        let secret = zeroize::Zeroizing::new([9_u8; 32]);

        store.save(&secret).unwrap();

        assert_eq!(
            std::fs::read(directory.path().join("device.key")).unwrap(),
            secret.as_ref()
        );
    }

    #[test]
    fn unknown_profile_is_rejected() {
        assert!(StorageProfile::from_env_value(Some("unknown")).is_err());
    }
}
