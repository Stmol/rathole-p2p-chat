//! Application startup and orchestration for the binary.
//!
//! This layer owns the order in which identity storage, contact persistence,
//! relay configuration, logging, the chat transport, and the terminal UI are
//! initialized. It passes values between those layers without leaking their
//! implementation details into the domain model.

mod chat_session;
mod discovery;
mod invitations;

use std::{env, io::Write, path::PathBuf};

use anyhow::{Context, Result};
use zeroize::Zeroizing;

use crate::{
    cli::{Cli, Command},
    domain::relay::built_in_relays,
    logging::{self, LogFields, Logger},
    network::chat::{ChatTransportConfig, IrohPathMode, PATH_MODE_ENV},
    network::identity::{generate_secret, peer_id_from_secret, restore_secret},
    storage::{
        ContactRepository, ProfileLock, RelayRepository, STORAGE_PROFILE_ENV, StorageProfile,
        TomlRelayRepository, account, friends::FriendRepository,
    },
    tracing_log,
    tui::{self, RelayView, TuiData},
};

use chat_session::{ChatSession, ChatSessionStartup};

fn write_report(
    mut output: impl Write,
    report: impl FnOnce(&mut dyn Write) -> std::io::Result<()>,
) -> std::io::Result<()> {
    report(&mut output)?;
    output.flush()
}

fn storage_profile() -> Result<StorageProfile> {
    let value = match env::var(STORAGE_PROFILE_ENV) {
        Ok(value) => Some(value),
        Err(env::VarError::NotPresent) => None,
        Err(env::VarError::NotUnicode(_)) => anyhow::bail!("{STORAGE_PROFILE_ENV} must be Unicode"),
    };
    StorageProfile::from_env_value(value.as_deref())
}

fn exclusive_profile() -> Result<(ProfileLock, PathBuf, StorageProfile)> {
    let profile = storage_profile()?;
    let directory = profile.data_dir()?;
    let lock = ProfileLock::acquire(&directory)?;
    Ok((lock, directory, profile))
}

fn exclusive_identity() -> Result<(ProfileLock, PathBuf, account::Identity)> {
    let (lock, directory, profile) = exclusive_profile()?;
    let identity = bootstrap_identity(profile, &directory)?;
    Ok((lock, directory, identity))
}

fn bootstrap_identity(
    profile: StorageProfile,
    directory: &std::path::Path,
) -> Result<account::Identity> {
    account::bootstrap(profile, directory, || {
        Zeroizing::new(generate_secret().to_bytes())
    })
    .with_context(|| format!("could not initialise identity in {}", directory.display()))
}

/// Runs the selected CLI command, and for the default command the full TUI
/// application lifecycle.
///
/// Startup loads or creates the device and account identities, initializes secret-safe
/// logging, reads contacts and relay configuration, starts the chat session,
/// and then runs the TUI. Shutdown is attempted after the TUI returns; the TUI
/// and transport results are both preserved so neither failure is discarded.
pub async fn run(cli: Cli) -> Result<()> {
    match cli.command {
        None => {
            print!("Opening local profile…");
            std::io::stdout().flush()?;
            let (
                _profile_lock,
                data_dir,
                account::Identity {
                    device,
                    created,
                    account_id,
                    authority,
                },
            ) = exclusive_identity()?;
            drop(authority);
            let secret_key = restore_secret(device.as_ref())?;
            drop(device);
            let peer_id = peer_id_from_secret(&secret_key);
            let logger = Logger::init(&data_dir, &peer_id)?;
            let trace_path = tracing_log::init(logger.path())?;
            eprintln!("Rathole debug log: {}", logger.path().display());
            eprintln!("Rathole iroh trace: {}", trace_path.display());
            logging::log_event(
                "application",
                "identity_ready",
                LogFields::default().detail("created", created.to_string()),
            );
            println!();
            let repository = FriendRepository::new(&data_dir, account_id, peer_id.clone());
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
                peer_id,
                account_id,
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
            let tui_result = tui::run(data, effect_tx, command_rx, created);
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
        Some(Command::Invite(command)) => invitations::run(command),
        Some(Command::Devices(command)) => invitations::devices(command),
        Some(Command::Discover(command)) => discovery::run(command).await,
        Some(Command::Account) => {
            let profile = storage_profile()?;
            let account = bootstrap_identity(profile, &profile.data_dir()?)?.account_id;
            write_report(std::io::stdout().lock(), |output| {
                writeln!(output, "{}", account.npub())
            })
            .context("account initialised but could not write account ID")
        }
        Some(command @ (Command::Contacts | Command::Identity)) => {
            println!(
                "{} is not implemented yet; launch `rathole` to open the TUI.",
                if matches!(command, Command::Contacts) {
                    "contacts"
                } else {
                    "identity"
                }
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
    let data_dir = storage_profile()?.data_dir()?;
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

#[cfg(test)]
mod tests {
    use std::io::{BufWriter, ErrorKind};

    #[test]
    fn report_propagates_errors_deferred_until_flush() {
        let destination: &mut [u8] = &mut [];
        let output = BufWriter::with_capacity(16, destination);
        let error = super::write_report(output, |writer| {
            writer.write_all(b"buffered").unwrap();
            Ok(())
        })
        .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::WriteZero);
    }
}
