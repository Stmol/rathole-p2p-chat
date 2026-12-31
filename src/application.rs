//! Application startup and orchestration for the binary.
//!
//! This layer owns the order in which identity storage, contact persistence,
//! relay configuration, logging, the chat transport, and the terminal UI are
//! initialized. It passes values between those layers without leaking their
//! implementation details into the domain model.

mod chat_session;

use std::env;

use anyhow::{Context, Result};
use iroh::SecretKey;
use zeroize::Zeroizing;

use crate::{
    cli::{Cli, Command},
    domain::{identity::PeerId, relay::built_in_relays},
    logging::{self, LogFields, Logger},
    network::chat::{ChatTransportConfig, IrohPathMode, PATH_MODE_ENV},
    network::identity::{generate_secret, peer_id_from_secret, restore_secret},
    storage::{
        ContactRepository, DeviceKeyStore, RelayRepository, STORAGE_PROFILE_ENV, StorageProfile,
        TomlContactRepository, TomlRelayRepository,
    },
    tracing_log,
    tui::{self, RelayView, TuiData},
};

use chat_session::{ChatSession, ChatSessionStartup};

/// Local identity produced by startup.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BootstrapData {
    /// Canonical local peer identity exposed by the current MVP.
    pub peer_id: PeerId,
    /// Whether this invocation created and persisted a new device identity.
    pub created: bool,
}

/// Loads an existing device secret or creates and persists a new one.
///
/// The returned [`BootstrapData`] describes the secret that the transport will
/// use. New secret bytes stay wrapped in `Zeroizing` until they reach the key
/// store; the Iroh key handed back to the caller is then owned by the session.
fn bootstrap_identity<K: DeviceKeyStore + ?Sized>(
    keys: &mut K,
) -> Result<(BootstrapData, SecretKey)> {
    if let Some(bytes) = keys.load()? {
        let secret = restore_secret(bytes.as_ref())?;
        return Ok((
            BootstrapData {
                peer_id: peer_id_from_secret(&secret),
                created: false,
            },
            secret,
        ));
    }

    let secret = generate_secret();
    let bytes = Zeroizing::new(secret.to_bytes());
    keys.save(&bytes)?;
    Ok((
        BootstrapData {
            peer_id: peer_id_from_secret(&secret),
            created: true,
        },
        secret,
    ))
}

/// Bootstraps only the identity portion of startup.
///
/// Used by tests and callers that inspect first-run behavior without starting
/// logging, storage repositories, or the TUI.
pub fn bootstrap<K: DeviceKeyStore + ?Sized>(keys: &mut K) -> Result<BootstrapData> {
    Ok(bootstrap_identity(keys)?.0)
}

/// Runs the selected CLI command, and for the default command the full TUI
/// application lifecycle.
///
/// Startup loads or creates the device identity, initializes secret-safe
/// logging, reads contacts and relay configuration, starts the chat session,
/// and then runs the TUI. Shutdown is attempted after the TUI returns; the TUI
/// and transport results are both preserved so neither failure is discarded.
pub async fn run(cli: Cli) -> Result<()> {
    match cli.command {
        None => {
            print!("Creating your peer identity…");
            use std::io::Write;
            std::io::stdout().flush()?;
            let profile_value = env::var(STORAGE_PROFILE_ENV).ok();
            let storage_profile = StorageProfile::from_env_value(profile_value.as_deref())?;
            let data_dir = storage_profile.data_dir()?;
            let mut keys = storage_profile.device_key_store(&data_dir)?;
            let (bootstrap, secret_key) = bootstrap_identity(keys.as_mut())?;
            let logger = Logger::init(&data_dir, &bootstrap.peer_id)?;
            let trace_path = tracing_log::init(logger.path())?;
            eprintln!("Rathole debug log: {}", logger.path().display());
            eprintln!("Rathole iroh trace: {}", trace_path.display());
            logging::log_event(
                "application",
                "identity_ready",
                LogFields::default().detail("created", bootstrap.created.to_string()),
            );
            println!();
            let repository = TomlContactRepository::new(data_dir.join("contacts.toml"));
            let contacts = repository.load()?;
            logging::log_event(
                "application",
                "contacts_loaded",
                LogFields::default().contacts(contacts.len()),
            );
            let relay_repository = TomlRelayRepository::new(data_dir.join("relays.toml"));
            let relays = load_relays(&relay_repository)?;
            logging::log_event(
                "application",
                "relays_loaded",
                LogFields::default()
                    .detail("relay_count", relays.len().to_string())
                    .detail(
                        "enabled_count",
                        relays
                            .iter()
                            .filter(|relay| relay.enabled)
                            .count()
                            .to_string(),
                    ),
            );
            let path_mode = env::var(PATH_MODE_ENV)
                .map(|value| IrohPathMode::parse(&value))
                .unwrap_or(Ok(IrohPathMode::Auto))
                .map_err(anyhow::Error::msg)?;
            let transport_config = ChatTransportConfig {
                path_mode,
                ..Default::default()
            };
            logging::log_event(
                "application",
                "chat_path_mode_selected",
                LogFields::default().detail("path_mode", path_mode.as_str()),
            );
            let data = TuiData::from_configuration(
                bootstrap.peer_id,
                contacts.clone(),
                relay_views(&relays),
                path_mode,
            );
            let (effect_tx, effect_rx) = tokio::sync::mpsc::channel(64);
            let (command_tx, command_rx) = std::sync::mpsc::channel();
            let session = ChatSession::start(
                ChatSessionStartup {
                    secret_key,
                    contacts,
                    relays,
                    repository,
                    relay_repository: Box::new(relay_repository),
                    transport: transport_config,
                },
                effect_rx,
                command_tx,
            )
            .await?;
            logging::log_event("application", "chat_session_started", LogFields::default());
            let tui_result = tui::run(data, effect_tx, command_rx, bootstrap.created);
            logging::log_event(
                "application",
                "tui_finished",
                LogFields::default().status(if tui_result.is_ok() { "ok" } else { "error" }),
            );
            let shutdown_result = session.shutdown().await;
            logging::log_event(
                "application",
                "application_shutdown",
                LogFields::default().status(if shutdown_result.is_ok() {
                    "ok"
                } else {
                    "error"
                }),
            );
            tui_result?;
            shutdown_result
        }
        Some(Command::Relays) => print_relays(cli_command_path_mode()?),
        Some(command) => {
            println!(
                "{} is not implemented yet; launch `rathole` to open the TUI.",
                command_name(command)
            );
            Ok(())
        }
    }
}

/// Reports the local relay configuration and the configured transport mode.
///
/// This is a read-only inspection: unlike startup it never seeds or rewrites the
/// configuration file, so running it cannot change what the TUI will use. When
/// nothing is stored yet, the shipped set is reported as the set the next launch
/// will seed.
fn print_relays(path_mode: IrohPathMode) -> Result<()> {
    let profile_value = env::var(STORAGE_PROFILE_ENV).ok();
    let storage_profile = StorageProfile::from_env_value(profile_value.as_deref())?;
    let data_dir = storage_profile.data_dir()?;
    let repository = TomlRelayRepository::new(data_dir.join("relays.toml"));
    // A rejected file is reported as an error here exactly as it is at startup,
    // so the inspection cannot describe a state the application would refuse to run in.
    let stored = repository.load()?;
    let (relays, origin) = if stored.is_empty() {
        (built_in_relays(), "shipped defaults (not yet stored)")
    } else {
        (stored, "stored configuration")
    };

    println!("Transport mode: {}", path_mode.display_label());
    println!("Relay configuration: {origin}");
    println!("Configuration file: {}", repository.path().display());
    if relays.is_empty() {
        println!("No relays configured.");
        return Ok(());
    }
    for relay in &relays {
        let source = match relay.source {
            crate::domain::relay::RelaySource::BuiltIn => "built-in",
            crate::domain::relay::RelaySource::User => "user",
        };
        let state = if relay.enabled { "enabled" } else { "disabled" };
        println!("  {state:<8} {source:<8} {}", relay.url);
    }
    println!();
    println!(
        "This reports configuration only. Per-relay reachability is not observed by this command or by the TUI yet."
    );
    Ok(())
}

/// Resolves the transport mode the next launch would use.
///
/// Shared by the command-line inspection so printed configuration matches the
/// TUI's startup behaviour exactly, including the explicit error for an invalid
/// environment value.
fn cli_command_path_mode() -> Result<IrohPathMode> {
    env::var(PATH_MODE_ENV)
        .map(|value| IrohPathMode::parse(&value))
        .unwrap_or(Ok(IrohPathMode::Auto))
        .map_err(anyhow::Error::msg)
}

/// Loads the local relay configuration, seeding the shipped set when absent.
///
/// A first run, or a configuration file that has never been written, produces the
/// relays shipped with this binary and persists them immediately so the user can
/// see, disable, or extend them. A stored configuration is used verbatim, so
/// disabling every relay survives a restart.
///
/// Both a rejected file and a failed write are hard errors. Continuing with a
/// substituted set would silently contradict the stored configuration — a
/// corrupt file would revive relays the user switched off — and a failed write
/// would make this run's relay choices differ from the next run's without saying
/// so.
fn load_relays(repository: &TomlRelayRepository) -> Result<Vec<crate::domain::relay::RelayServer>> {
    let stored = repository.load().with_context(|| {
        format!(
            "could not load relay configuration from {}",
            repository.path().display()
        )
    })?;
    if !stored.is_empty() {
        return Ok(stored);
    }
    let built_in = built_in_relays();
    repository.replace(&built_in).with_context(|| {
        format!(
            "could not store the shipped relay set in {}",
            repository.path().display()
        )
    })?;
    Ok(built_in)
}

/// Converts relay configuration into the rows displayed by the TUI.
fn relay_views(relays: &[crate::domain::relay::RelayServer]) -> Vec<RelayView> {
    relays
        .iter()
        .enumerate()
        .map(|(id, relay)| RelayView {
            id,
            url: relay.url.clone(),
            source: relay.source,
            enabled: relay.enabled,
        })
        .collect()
}

fn command_name(command: Command) -> &'static str {
    match command {
        Command::Contacts => "contacts",
        Command::Relays => "relays",
        Command::Identity => "identity",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct MemoryKeyStore {
        secret: RefCell<Option<Zeroizing<[u8; 32]>>>,
    }

    impl DeviceKeyStore for MemoryKeyStore {
        fn load(&self) -> Result<Option<Zeroizing<[u8; 32]>>> {
            Ok(self.secret.borrow().clone())
        }

        fn save(&self, secret: &Zeroizing<[u8; 32]>) -> Result<()> {
            *self.secret.borrow_mut() = Some(secret.clone());
            Ok(())
        }
    }

    #[test]
    fn bootstrap_creates_once_then_reuses_the_same_peer_id() {
        let mut keys = MemoryKeyStore::default();
        let first = bootstrap(&mut keys).unwrap();
        let second = bootstrap(&mut keys).unwrap();

        assert!(first.created);
        assert!(!second.created);
        assert_eq!(first.peer_id, second.peer_id);
    }

    #[test]
    fn bootstrap_with_file_store_reuses_the_same_peer_id() {
        let directory = tempfile::tempdir().unwrap();
        let mut keys = crate::storage::FileDeviceKeyStore::new(directory.path().join("device.key"));

        let first = bootstrap(&mut keys).unwrap();
        let second = bootstrap(&mut keys).unwrap();

        assert!(first.created);
        assert!(!second.created);
        assert_eq!(first.peer_id, second.peer_id);
    }
}
