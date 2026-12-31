//! Application startup and orchestration for the binary.
//!
//! This layer owns the order in which identity storage, contact persistence,
//! relay configuration, logging, the chat transport, and the terminal UI are
//! initialized. It passes values between those layers without leaking their
//! implementation details into the domain model.

mod chat_session;
pub mod contacts;
pub mod discovery;
mod interactive;
mod invitations;
use interactive::failure;

use std::{env, io::Write, path::PathBuf};

use anyhow::{Context, Result};

use crate::{
    cli::{Cli, Command},
    domain::relay::{RelayServer, RelaySource},
    logging::{self, LogFields, Logger},
    network::chat::{ChatTransportConfig, IrohPathMode, PATH_MODE_ENV},
    network::identity::{peer_id_from_secret, restore_secret},
    storage::{
        ProfileLock, STORAGE_PROFILE_ENV, StorageProfile, account,
        settings::{SettingsPaths, SettingsSource},
        sqlite::Repository,
    },
    tracing_log,
    tui::{self, RelayView, TransportMode, TuiData},
};

use chat_session::{ChatSession, ChatSessionStartup};

fn write_report(
    mut output: impl Write,
    report: impl FnOnce(&mut dyn Write) -> std::io::Result<()>,
) -> std::io::Result<()> {
    report(&mut output)?;
    output.flush()
}

fn optional_env(name: &str) -> Result<Option<String>> {
    match env::var(name) {
        Ok(value) => Ok(Some(value)),
        Err(env::VarError::NotPresent) => Ok(None),
        Err(env::VarError::NotUnicode(_)) => anyhow::bail!("{name} must be Unicode"),
    }
}

fn storage_profile() -> Result<StorageProfile> {
    StorageProfile::from_env_value(optional_env(STORAGE_PROFILE_ENV)?.as_deref())
}

fn launch_configuration(
    profile: StorageProfile,
    directory: &std::path::Path,
) -> Result<(SettingsPaths, Option<IrohPathMode>)> {
    let paths = SettingsPaths::new(profile, directory)?;
    let temporary = optional_env(PATH_MODE_ENV)?
        .as_deref()
        .map(IrohPathMode::parse)
        .transpose()
        .map_err(anyhow::Error::msg)?;
    Ok((paths, temporary))
}

fn launch_mode(temporary: Option<IrohPathMode>, saved: IrohPathMode) -> TransportMode {
    match temporary {
        Some(active) => TransportMode::Temporary { active, saved },
        None => TransportMode::Saved(saved),
    }
}

fn check_launch(mode: IrohPathMode, relays: &[RelayServer]) -> Result<()> {
    anyhow::ensure!(
        !mode.uses_relay() || relays.iter().any(|relay| relay.enabled),
        "{} requires an enabled relay. Enable one in config.toml or launch with {PATH_MODE_ENV}=direct-only (announces your peer ID, local addresses and UDP port on the LAN).",
        mode.as_str()
    );
    Ok(())
}

fn exclusive_profile() -> Result<(ProfileLock, PathBuf, StorageProfile)> {
    let profile = storage_profile()?;
    let directory = profile.data_dir()?;
    let lock = ProfileLock::acquire(&directory)?;
    Ok((lock, directory, profile))
}

fn exclusive_identity() -> Result<(ProfileLock, Repository, account::Identity)> {
    let (lock, _, profile) = exclusive_profile()?;
    let (identity, repository) = account::bootstrap(profile, &lock)?;
    Ok((lock, repository, identity))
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
            write_report(std::io::stdout().lock(), |out| {
                writeln!(out, "Opening local profile…")
            })
            .map_err(|error| anyhow::anyhow!("Write startup notice: {}", error.kind()))?;
            let (lock, data_dir, profile) = exclusive_profile()
                .map_err(failure("Open and lock local profile. Check RATHOLE_STORAGE_PROFILE and close other Rathole sessions", "profile directory or exclusive lock unavailable"))?;
            let (paths, temporary) = launch_configuration(profile, &data_dir).map_err(failure(
                "Read config.toml location and RATHOLE_IROH_PATH_MODE",
                "check the settings directory and use auto, relay-only or direct-only",
            ))?;
            let lock = std::sync::Arc::new(lock);
            let settings = paths.adopt(lock.clone()).map_err(failure(
                "Load settings. Check the indicated file before restarting",
                "config.toml is invalid or unavailable",
            ))?;
            let transport_mode = launch_mode(temporary, settings.settings().mode());
            let path_mode = transport_mode.active();
            let relays = settings.settings().relays();
            check_launch(path_mode, relays)?;
            let (identity, mut database) = account::bootstrap(profile, &lock)
                .map_err(failure("Open account and contacts. Check credentials and profile integrity before retrying", "identity or contact verification failed"))?;
            let account::Identity {
                device,
                created,
                account_id: _,
                authority,
            } = identity;
            drop(authority);
            let secret_key = restore_secret(device.as_ref())
                .map_err(failure("Restore device credentials", "invalid stored key"))?;
            drop(device);
            let peer_id = peer_id_from_secret(&secret_key);
            let logger = Logger::init(&data_dir, &peer_id).map_err(|error| {
                anyhow::anyhow!(
                    "Open diagnostic log: {}. Check RATHOLE_LOG_FILE and choose a writable file.",
                    error.kind()
                )
            })?;
            tracing_log::init(logger.path()).map_err(|error| {
                anyhow::anyhow!(
                    "Start Iroh trace: {}. Check RATHOLE_TRACE_FILTER and the log directory.",
                    error.kind()
                )
            })?;
            logging::log_event(
                "application",
                "identity_ready",
                LogFields::default().detail("created", created.to_string()),
            );
            // A stopped profile can be edited outside the application's settings
            // service. Disable removed targets before the next live edit.
            let policy = settings.settings().nostr();
            let expected = database
                .load()
                .map_err(failure("Load contacts", "database verification failed"))?;
            let snapshot = database
                .restrict_publication(&expected, policy, policy)
                .map_err(failure(
                    "Check publication permissions",
                    "could not reconcile saved decisions",
                ))?;
            drop(database);
            let contacts = chat_session::contacts::Contacts::from_snapshot(&snapshot);
            let repository = contacts::ContactBook::new(profile, lock, snapshot);
            logging::log_event(
                "application",
                "contacts_loaded",
                LogFields::default().contacts(contacts.len()),
            );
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
                repository
                    .profile_view(policy)
                    .map_err(failure("Load Profile", "invalid saved account state"))?,
                contacts.views(),
                relay_views(relays),
                transport_mode,
                policy.clone(),
            );
            let (effect_tx, effect_rx) = tokio::sync::mpsc::channel(64);
            let (command_tx, command_rx) = std::sync::mpsc::channel();
            let session = ChatSession::start(
                ChatSessionStartup {
                    secret_key,
                    contacts,
                    repository,
                    settings,
                    temporary_mode: temporary.is_some(),
                    transport: transport_config,
                },
                effect_rx,
                command_tx,
            )
            .await
            .map_err(failure(
                "Start chat. Check network settings and relay availability",
                "transport initialization failed",
            ))?;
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
            match (tui_result, shutdown_result) {
                (Err(ui), Err(session)) => Err(session.context(format!("TUI failed: {ui:#}"))),
                (ui, session) => ui.and(session),
            }
        }
        Some(Command::Relays) => print_relays(),
        Some(Command::Invite(command)) => invitations::run(command),
        Some(Command::Devices(command)) => invitations::devices(command),
        Some(Command::Discover(command)) => discovery::run(command).await,
        Some(Command::Account) => {
            let profile = storage_profile()?;
            let account = account::inspect(profile, &profile.data_dir()?)?.account_id;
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

/// Inspection never takes a writer lock, opens credentials or completes adoption.
fn print_relays() -> Result<()> {
    let profile = storage_profile()?;
    let (paths, temporary) = launch_configuration(profile, &profile.data_dir()?)?;
    let (source, settings) = paths.inspect()?;
    let origin = match source {
        SettingsSource::Defaults => "shipped defaults (not yet stored)",
        SettingsSource::Legacy => "legacy relays.toml (not yet adopted)",
        SettingsSource::VersionOne | SettingsSource::Current => "config.toml",
    };
    let mode = launch_mode(temporary, settings.mode()).active();
    write_report(std::io::stdout().lock(), |out| {
        writeln!(out, "Transport mode: {} ({})", mode.display_label(), mode.as_str())?;
        if temporary.is_some() {
            writeln!(out, "Temporary override: {PATH_MODE_ENV}. Mode without override: {}", settings.mode().as_str())?;
        }
        writeln!(out, "Relay configuration: {origin}")?;
        writeln!(out, "Configuration file: {:?}", paths.config_path())?;
        if settings.relays().is_empty() {
            writeln!(out, "No relays configured.")?;
        }
        for relay in settings.relays() {
            let source = match relay.source {
                RelaySource::BuiltIn => "built-in",
                RelaySource::User => "user",
            };
            let state = if relay.enabled { "enabled" } else { "disabled" };
            writeln!(out, "  {state:<8} {source:<8} {}", relay.url)?;
        }
        if let Err(error) = check_launch(mode, settings.relays()) {
            writeln!(out, "Cannot start: {error}")?;
        }
        writeln!(out, "Configuration only. This command does not check reachability.")?;
        writeln!(out, "Enabled rows are home relay candidates for this device. It may still contact a disabled relay to reach a peer using it as their home relay.")?;
        writeln!(out, "Direct-only disables chat relaying but does not guarantee LAN isolation.")
    }).context("could not write relay configuration report")
}

/// Converts relay configuration into the rows displayed by the TUI.
fn relay_views(relays: &[RelayServer]) -> Vec<RelayView> {
    relays
        .iter()
        .enumerate()
        .map(|(id, relay)| RelayView {
            id,
            origin: relay.origin(),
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
