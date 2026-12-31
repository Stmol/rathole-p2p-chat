//! The profile lock travels with the sole writable settings snapshot.
//! Inspection never creates directories or advances adoption.

mod schema;
#[cfg(test)]
mod tests;

use std::{
    fs,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result, anyhow, ensure};

use super::{
    ParentSyncError, ProfileLock, StorageProfile, create_private_directory, project_dirs,
    sqlite::{Repository, Snapshot},
    sync_public_parent, write_public,
};
pub(crate) use schema::Settings;

/// Only schema diagnostics generated without rejected input or file paths
/// may be used for interactive recovery. CLI inspection retains the path.
#[derive(Debug, thiserror::Error)]
#[error("{reason} in {path:?}")]
pub(crate) struct DocumentIssue {
    path: PathBuf,
    document: &'static str,
    reason: String,
}

impl DocumentIssue {
    pub(crate) fn report(&self) -> String {
        format!("{}: {}", self.document, self.reason)
    }
}

#[derive(Debug, thiserror::Error)]
#[error("{error:#}")]
pub(crate) struct ReadFailure {
    pub(crate) document: &'static str,
    pub(crate) error: anyhow::Error,
}

fn reading(document: &'static str) -> impl FnOnce(anyhow::Error) -> anyhow::Error {
    move |error| {
        if error.is::<DocumentIssue>() {
            return error;
        }
        ReadFailure { document, error }.into()
    }
}

const INITIALIZED: &[u8] = b"1";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SettingsSource {
    Defaults,
    Legacy,
    VersionOne,
    Current,
}

pub(crate) struct SettingsPaths {
    config: PathBuf,
    legacy: PathBuf,
    marker: PathBuf,
}

impl SettingsPaths {
    pub(crate) fn new(profile: StorageProfile, data_dir: &Path) -> Result<Self> {
        let directory = match profile {
            StorageProfile::Keychain => project_dirs()?.config_dir().to_owned(),
            StorageProfile::DevFile => data_dir.join("dev"),
        };
        Ok(Self {
            config: directory.join("config.toml"),
            legacy: data_dir.join("relays.toml"),
            marker: data_dir.join("config.initialized"),
        })
    }

    pub(crate) fn config_path(&self) -> &Path {
        &self.config
    }

    fn read_config(&self) -> Result<Option<Vec<u8>>> {
        // A dev/ symlink to its parent would silently share Linux settings
        // with the normal profile while holding an unrelated lock.
        let directory = self.config.parent().expect("settings path has a directory");
        match fs::symlink_metadata(directory) {
            Ok(metadata) => ensure!(
                metadata.is_dir(),
                "expected a settings directory at {directory:?}"
            ),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(error).with_context(|| format!("could not inspect {directory:?}"));
            }
        }
        read_regular(&self.config)
    }

    fn initialized(&self) -> Result<bool> {
        let Some(file) = open_regular(&self.marker)? else {
            return Ok(false);
        };
        // One byte of evidence and at most one byte proving trailing data.
        let mut bytes = Vec::new();
        file.take(2)
            .read_to_end(&mut bytes)
            .with_context(|| format!("could not read {:?}", self.marker))?;
        ensure!(
            bytes == INITIALIZED,
            DocumentIssue {
                path: self.marker.clone(),
                document: "config.initialized",
                reason: "invalid initialization marker, expected one ASCII byte 1".into(),
            }
        );
        Ok(true)
    }

    pub(crate) fn inspect(&self) -> Result<(SettingsSource, Settings)> {
        let initialized = self.initialized().map_err(reading("config.initialized"))?;
        if let Some(bytes) = self.read_config().map_err(reading("config.toml"))? {
            let (version, settings) = Settings::decode_versioned(&self.config, &bytes)?;
            let source = if version == 1 {
                SettingsSource::VersionOne
            } else {
                SettingsSource::Current
            };
            return Ok((source, settings));
        }
        if initialized {
            return Err(super::ProfileIssue::MissingSettings(self.config.clone()).into());
        }
        if let Some(bytes) = read_regular(&self.legacy).map_err(reading("relays.toml"))? {
            return Ok((
                SettingsSource::Legacy,
                Settings::legacy(&self.legacy, &bytes)?,
            ));
        }
        Ok((SettingsSource::Defaults, Settings::shipped()?))
    }

    /// The new file wins even before the marker is durable. Interrupted
    /// adoption can therefore finish without re-importing obsolete choices.
    pub(crate) fn adopt(self, lock: Arc<ProfileLock>) -> Result<SettingsStore> {
        ensure!(
            self.marker.parent() == Some(&lock.directory),
            "settings do not belong to locked profile {:?}",
            lock.directory
        );
        let (source, policy) = self.inspect()?;
        if source != SettingsSource::Current {
            let directory = self.config.parent().expect("settings path has a directory");
            create_private_directory(directory)
                .with_context(|| format!("could not prepare settings directory {directory:?}"))?;
            write_public(&self.config, &policy.encode()?)
                .with_context(|| format!("could not initialize {:?}", self.config))?;
        }
        let bytes = self
            .read_config()?
            .with_context(|| format!("settings disappeared at {:?}", self.config))?;
        ensure!(
            Settings::decode(&self.config, &bytes)? == policy,
            "settings changed during initialization at {:?}",
            self.config
        );
        let initialized = self.initialized()?;
        if source == SettingsSource::Current {
            if !initialized {
                fs::File::options()
                    .read(true)
                    .write(cfg!(windows))
                    .open(&self.config)
                    .and_then(|file| file.sync_all())
                    .with_context(|| format!("could not sync {:?}", self.config))?;
            }
            sync_public_parent(&self.config)
                .with_context(|| format!("could not sync parent of {:?}", self.config))?;
        }
        if initialized {
            sync_public_parent(&self.marker)
                .with_context(|| format!("could not sync parent of {:?}", self.marker))?;
        } else {
            // A previous launch may have created the directory but failed
            // before its parent was synced. The marker may live elsewhere.
            let directory = self.config.parent().expect("settings path has a directory");
            sync_public_parent(directory).with_context(|| {
                format!("could not sync parent of settings directory {directory:?}")
            })?;
            write_public(&self.marker, INITIALIZED)
                .with_context(|| format!("could not record initialization at {:?}", self.marker))?;
        }
        Ok(SettingsStore {
            _lock: lock,
            paths: self,
            current: PreviousSettings { policy, bytes },
            #[cfg(test)]
            faults: Faults::default(),
            #[cfg(test)]
            _directory: None,
        })
    }
}

/// A missing directory entry alone means absence. In particular a dangling
/// symlink must never trigger initialization from legacy data or defaults.
fn open_regular(path: &Path) -> Result<Option<fs::File>> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("could not inspect {path:?}")),
    };
    ensure!(metadata.is_file(), "expected a regular file at {path:?}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(
            metadata.nlink() == 1,
            "refusing hard-linked settings file at {path:?}"
        );
    }
    Ok(Some(
        fs::File::open(path).with_context(|| format!("could not read {path:?}"))?,
    ))
}

fn read_regular(path: &Path) -> Result<Option<Vec<u8>>> {
    let Some(mut file) = open_regular(path)? else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .with_context(|| format!("could not read {path:?}"))?;
    Ok(Some(bytes))
}

pub(crate) struct SettingsStore {
    _lock: Arc<ProfileLock>,
    paths: SettingsPaths,
    current: PreviousSettings,
    #[cfg(test)]
    faults: Faults,
    #[cfg(test)]
    _directory: Option<tempfile::TempDir>,
}

pub(crate) struct PreviousSettings {
    policy: Settings,
    bytes: Vec<u8>,
}

/// A durable withdrawal survives even when replacing the TOML document fails.
#[derive(Debug)]
#[must_use]
pub(crate) struct NostrSave {
    pub(crate) withdrawn: bool,
    pub(crate) file: Result<Option<String>>,
}

/// A pre-write conflict blocks edits without changing the running transport.
#[derive(Debug, thiserror::Error)]
#[error("settings recovery required: {0:#}")]
pub(crate) struct StaleSettings(anyhow::Error);

/// A visible replacement with unresolved durability must stop live use.
#[derive(Debug, thiserror::Error)]
#[error("settings recovery required: {0:#}")]
pub(crate) struct UncertainSettings(anyhow::Error);

impl SettingsStore {
    pub(crate) fn verify_owner(&self, lock: &Arc<ProfileLock>) -> Result<()> {
        ensure!(
            Arc::ptr_eq(&self._lock, lock),
            "settings belong to another profile guard"
        );
        self.verify_current()
    }

    pub(crate) fn settings(&self) -> &Settings {
        &self.current.policy
    }

    pub(crate) fn config_path(&self) -> &Path {
        self.paths.config_path()
    }

    pub(crate) fn verify_current(&self) -> Result<()> {
        self.verify_visible(&self.current.bytes)
            .map_err(|error| StaleSettings(error).into())
    }

    fn verify_visible(&self, expected: &[u8]) -> Result<()> {
        ensure!(
            self.paths.initialized()?,
            "missing initialization marker {:?}",
            self.paths.marker
        );
        let path = self.config_path();
        ensure!(
            self.paths.read_config()?.as_deref() == Some(expected),
            "settings changed externally at {path:?}; restart before editing"
        );
        Ok(())
    }

    pub(crate) fn save(
        &mut self,
        candidate: Settings,
    ) -> Result<(PreviousSettings, Option<String>)> {
        ensure!(
            candidate.nostr() == self.settings().nostr(),
            "Nostr changes require publication consent reconciliation"
        );
        let bytes = candidate.encode()?;
        self.replace(PreviousSettings {
            policy: candidate,
            bytes,
        })
    }

    /// Withdraw consent before replacement. A crash may require new approval
    /// but cannot leave a removed destination eligible after re-enabling it.
    pub(crate) fn save_nostr(
        &mut self,
        db: &mut Repository,
        expected: &Snapshot,
        next: crate::domain::nostr::NostrPolicy,
    ) -> Result<(Snapshot, NostrSave)> {
        self.verify_current()?;
        let mut policy = self.settings().clone();
        policy.nostr = next;
        let bytes = policy.encode()?;
        #[cfg(test)]
        ensure!(!self.faults.restriction, "injected restriction failure");
        let committed = db
            .restrict_publication(expected, self.settings().nostr(), policy.nostr())
            .context("could not reconcile publication permissions")?;
        // Restriction can only change enabled targets to disabled.
        let withdrawn = committed.discovery.publication != expected.discovery.publication;
        let file = if self.settings().nostr() == policy.nostr() {
            Ok(None)
        } else {
            self.replace(PreviousSettings { policy, bytes })
                .map(|(_, warning)| warning)
                .context("could not save Nostr policy")
        };
        Ok((committed, NostrSave { withdrawn, file }))
    }

    pub(crate) fn restore(&mut self, previous: PreviousSettings) -> Result<Option<String>> {
        #[cfg(test)]
        if self.faults.fail_restore_sync {
            self.fail_parent_sync(2);
        }
        ensure!(
            previous.policy.nostr() == self.settings().nostr(),
            "cannot roll back another Nostr policy"
        );
        self.replace(previous).map(|(_, warning)| warning)
    }

    fn replace(&mut self, next: PreviousSettings) -> Result<(PreviousSettings, Option<String>)> {
        #[cfg(test)]
        if std::mem::take(&mut self.faults.diverge) {
            fs::write(self.config_path(), "# edited externally")?;
        }
        self.verify_current()?;
        let path = &self.paths.config;
        #[cfg(test)]
        self.faults.before_write()?;
        let result = write_public(path, &next.bytes);
        #[cfg(test)]
        let result = result.and_then(|()| self.faults.parent_sync());
        let warning = match result {
            Ok(()) => None,
            Err(error) if error.is::<ParentSyncError>() => {
                let retry = self.verify_visible(&next.bytes).and_then(|()| {
                    #[cfg(test)]
                    self.faults.parent_sync()?;
                    sync_public_parent(path)
                });
                if let Err(cause) = retry {
                    return Err(UncertainSettings(anyhow!("uncertain durability at {path:?}: {error:#}; reconciliation failed: {cause:#}")).into());
                }
                Some(format!("{path:?}: {error:#}; verified and synced on retry"))
            }
            Err(error) => return Err(error).with_context(|| format!("could not replace {path:?}")),
        };
        Ok((std::mem::replace(&mut self.current, next), warning))
    }

    #[cfg(test)]
    pub(crate) fn keep_directory(&mut self, temp_dir: tempfile::TempDir) {
        self._directory = Some(temp_dir);
    }

    #[cfg(test)]
    pub(crate) fn fail_restriction(&mut self) {
        self.faults.restriction = true;
    }

    #[cfg(test)]
    pub(crate) fn fail_parent_sync(&mut self, attempts: usize) {
        self.faults.failed_syncs = attempts;
    }

    #[cfg(test)]
    pub(crate) fn diverge_before_replace(&mut self) {
        self.faults.diverge = true;
    }

    #[cfg(test)]
    pub(crate) fn fail_restore_sync(&mut self) {
        self.faults.fail_restore_sync = true;
    }

    #[cfg(test)]
    pub(crate) fn fail_write_after(&mut self, successful_writes: usize) {
        self.faults.writes_left = Some(successful_writes);
    }
}

#[cfg(test)]
#[derive(Default)]
struct Faults {
    diverge: bool,
    fail_restore_sync: bool,
    restriction: bool,
    failed_syncs: usize,
    writes_left: Option<usize>,
}

#[cfg(test)]
impl Faults {
    fn parent_sync(&mut self) -> Result<()> {
        if self.failed_syncs > 0 {
            self.failed_syncs -= 1;
            return Err(
                ParentSyncError(std::io::Error::other("injected parent sync failure")).into(),
            );
        }
        Ok(())
    }

    fn before_write(&mut self) -> Result<()> {
        match self.writes_left {
            Some(0) => {
                self.writes_left = None;
                anyhow::bail!("injected settings write failure")
            }
            Some(count) => self.writes_left = Some(count - 1),
            None => {}
        }
        Ok(())
    }
}
