//! TOML persistence for the local relay configuration.
//!
//! Relay configuration is public configuration, not a secret: it is stored next
//! to `contacts.toml` in the application data directory and never in the platform
//! keychain. The repository mirrors [`super::contacts_toml`] so both files share
//! the same atomic-write and validation behaviour.

use std::{
    collections::HashSet,
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::domain::relay::{BUILT_IN_RELAY_SET_VERSION, RelayServer};

/// On-disk document version for the relay configuration file.
///
/// Relay configuration is an internal surface with no compatibility promise, so a
/// document whose shape no longer matches is rejected rather than migrated. The
/// version changes whenever the stored shape changes, which is why version 2
/// requires every field explicitly instead of completing missing ones with
/// defaults.
const RELAYS_FILE_VERSION: u8 = 2;

#[derive(Deserialize, Serialize)]
struct RelaysFile {
    version: u8,
    /// Revision of the shipped relay set this configuration was derived from.
    ///
    /// Recorded so a later binary can tell whether the built-in entries predate
    /// the relay set it ships, without discarding user entries.
    built_in_version: u8,
    /// Configured relays.
    relays: Vec<RelayServer>,
}

/// Reads and replaces the local relay configuration.
///
/// Implementations own the storage medium only. They do not decide which relays
/// the transport uses and do not perform network work.
pub trait RelayRepository {
    /// Loads the stored relay configuration.
    ///
    /// A missing file is not an error and yields an empty list, which callers
    /// treat as "no local configuration yet" so they can seed the shipped set.
    fn load(&self) -> Result<Vec<RelayServer>>;

    /// Atomically replaces the stored relay configuration.
    fn replace(&self, relays: &[RelayServer]) -> Result<()>;
}

/// TOML-backed [`RelayRepository`].
pub struct TomlRelayRepository {
    path: PathBuf,
}

impl TomlRelayRepository {
    /// Creates a repository that reads and writes `path`.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Returns the configuration file path.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl RelayRepository for TomlRelayRepository {
    fn load(&self) -> Result<Vec<RelayServer>> {
        let contents = match std::fs::read_to_string(&self.path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => {
                return Err(error).with_context(|| {
                    format!("could not read relays file {}", self.path.display())
                });
            }
        };

        let document: RelaysFile = toml::from_str(&contents).with_context(|| {
            format!(
                "relays file {} does not match the supported schema (version {})",
                self.path.display(),
                RELAYS_FILE_VERSION
            )
        })?;

        // Relay configuration is an internal surface with no compatibility
        // promise, so anything that is not exactly the current version is
        // rejected instead of migrated or completed with defaults.
        if document.version != RELAYS_FILE_VERSION {
            anyhow::bail!(
                "relays file {} declares version {}, but version {} is the only supported one",
                self.path.display(),
                document.version,
                RELAYS_FILE_VERSION
            );
        }

        // The transport must receive URLs it can use without a second validation
        // pass, so reject unusable entries here, naming each offender.
        let mut seen = HashSet::new();
        for relay in &document.relays {
            relay.url.parse::<iroh::RelayUrl>().map_err(|error| {
                anyhow::anyhow!(
                    "relays file {} contains the unusable relay URL {:?}: {error}",
                    self.path.display(),
                    relay.url
                )
            })?;
            // Duplicate URLs would make enable/disable ambiguous, because the UI
            // and the transport both address a relay by its URL.
            if !seen.insert(relay.url.as_str()) {
                anyhow::bail!(
                    "relays file {} contains the duplicate relay URL {:?}",
                    self.path.display(),
                    relay.url
                );
            }
        }

        Ok(document.relays)
    }

    fn replace(&self, relays: &[RelayServer]) -> Result<()> {
        let mut relays = relays.to_vec();
        relays.sort_by(|left, right| left.url.cmp(&right.url));
        relays.dedup_by(|left, right| left.url == right.url);
        let document = toml::to_string_pretty(&RelaysFile {
            version: RELAYS_FILE_VERSION,
            built_in_version: BUILT_IN_RELAY_SET_VERSION,
            relays,
        })?;
        let parent = self.path.parent().context("relays path has no parent")?;
        std::fs::create_dir_all(parent)?;
        let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
        temporary.write_all(document.as_bytes())?;
        temporary.flush()?;
        temporary.persist(&self.path).map_err(|error| error.error)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::relay::{RelaySource, built_in_relays};

    fn repository_for(directory: &tempfile::TempDir) -> TomlRelayRepository {
        TomlRelayRepository::new(directory.path().join("relays.toml"))
    }

    #[test]
    fn missing_file_loads_as_empty_so_callers_can_seed_defaults() {
        let directory = tempfile::tempdir().unwrap();
        assert!(repository_for(&directory).load().unwrap().is_empty());
    }

    #[test]
    fn round_trip_preserves_enabled_flags_and_source() {
        let directory = tempfile::tempdir().unwrap();
        let repository = repository_for(&directory);
        let mut relays = built_in_relays();
        relays[1].enabled = false;
        relays.push(RelayServer::new(
            "https://relay.example.test.",
            RelaySource::User,
        ));

        repository.replace(&relays).unwrap();
        let loaded = repository.load().unwrap();

        let mut expected = relays;
        expected.sort_by(|left, right| left.url.cmp(&right.url));
        assert_eq!(loaded, expected);
    }

    #[test]
    fn duplicate_urls_on_disk_are_rejected() {
        let directory = tempfile::tempdir().unwrap();
        let repository = repository_for(&directory);
        std::fs::write(
            repository.path(),
            r#"
version = 2
built_in_version = 2

[[relays]]
url = "https://relay.example.test."
source = "user"
enabled = true

[[relays]]
url = "https://relay.example.test."
source = "built_in"
enabled = true
"#,
        )
        .unwrap();

        assert!(repository.load().is_err());
    }

    #[test]
    fn unsupported_file_version_is_rejected() {
        let directory = tempfile::tempdir().unwrap();
        let repository = repository_for(&directory);
        std::fs::write(
            repository.path(),
            "version = 99\nbuilt_in_version = 2\nrelays = []\n",
        )
        .unwrap();

        let error = repository.load().unwrap_err().to_string();
        assert!(error.contains("99"), "{error}");
        assert!(error.contains("only supported"), "{error}");
    }

    /// A document from an older shape must be rejected, not reinterpreted.
    ///
    /// Reinterpreting it as "no relays configured" would silently seed and then
    /// overwrite a document this binary does not understand.
    #[test]
    fn older_shape_document_is_rejected() {
        let directory = tempfile::tempdir().unwrap();
        let repository = repository_for(&directory);
        std::fs::write(
            repository.path(),
            "version = 1\nbuilt_in_version = 1\n\n[[relays]]\nurl = \"https://relay.example.test.\"\nsource = \"user\"\n",
        )
        .unwrap();

        let error = repository.load().unwrap_err().to_string();
        assert!(error.contains("schema"), "{error}");
    }

    /// A document from an unrelated schema must be rejected too.
    #[test]
    fn foreign_schema_file_is_rejected() {
        let directory = tempfile::tempdir().unwrap();
        let repository = repository_for(&directory);
        std::fs::write(
            repository.path(),
            "version = 1\nselected = \"https://relay.example.test./\"\nselection_attempted = true\n",
        )
        .unwrap();

        let error = repository.load().unwrap_err().to_string();
        assert!(error.contains("schema"), "{error}");
    }

    /// An entry missing a field must be rejected rather than completed.
    #[test]
    fn relay_entry_without_the_enabled_flag_is_rejected() {
        let directory = tempfile::tempdir().unwrap();
        let repository = repository_for(&directory);
        std::fs::write(
            repository.path(),
            "version = 2\nbuilt_in_version = 2\n\n[[relays]]\nurl = \"https://relay.example.test.\"\nsource = \"user\"\n",
        )
        .unwrap();

        assert!(repository.load().is_err());
    }

    /// An unusable URL must be reported with the offending value.
    #[test]
    fn unusable_relay_url_is_rejected_with_the_offending_value() {
        let directory = tempfile::tempdir().unwrap();
        let repository = repository_for(&directory);
        std::fs::write(
            repository.path(),
            "version = 2\nbuilt_in_version = 2\n\n[[relays]]\nurl = \"not a relay\"\nsource = \"user\"\nenabled = true\n",
        )
        .unwrap();

        let error = repository.load().unwrap_err().to_string();
        assert!(error.contains("not a relay"), "{error}");
        assert!(error.contains("unusable"), "{error}");
    }

    #[test]
    fn invalid_toml_is_rejected() {
        let directory = tempfile::tempdir().unwrap();
        let repository = repository_for(&directory);
        std::fs::write(repository.path(), "relays = [oops").unwrap();

        assert!(repository.load().is_err());
    }

    #[test]
    fn replace_is_sorted_and_deduplicated() {
        let directory = tempfile::tempdir().unwrap();
        let repository = repository_for(&directory);
        let duplicated = RelayServer::new("https://b.example.test.", RelaySource::User);
        let first = RelayServer::new("https://a.example.test.", RelaySource::User);

        repository
            .replace(&[duplicated.clone(), first.clone(), duplicated.clone()])
            .unwrap();

        // Sorted by URL, with the repeated entry collapsed to one row.
        assert_eq!(repository.load().unwrap(), vec![first, duplicated]);
    }
}
