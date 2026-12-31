//! One serialized settings transaction per UI edit. The store owns saved bytes,
//! the running transport owns active mode, and only a successful swap changes
//! the UI. A launch override remains temporary across all subsequent edits.

use super::{
    AppliedTransport, ContactRepository, IrohPathMode, RelayServer, RelaySource, SessionRuntime,
    UiCommand,
};
use crate::{
    application::relay_views,
    logging::{self, LogFields},
    network::chat::PATH_MODE_ENV,
    storage::settings::{StaleSettings, UncertainSettings},
};
use anyhow::{Context, Result, ensure};

const RECOVERY: &str = "Verify config.toml while stopped and restore the intended mode and relays before restarting. The file may contain direct-only, which announces your public peer ID, local addresses and UDP port on the LAN on every launch without an override.";

#[derive(Debug, thiserror::Error)]
#[error("{0} Could not restore previous settings")]
struct RestoreFailed(String);

pub(super) enum Edit {
    Mode(IrohPathMode),
    Enable { url: String, enabled: bool },
    Add(String),
    Remove(String),
}

impl<R: ContactRepository> SessionRuntime<R> {
    /// An unresolved durability error stops the event loop and propagates through
    /// session shutdown after terminal restoration. Other errors stay visible in
    /// the running UI, including the reason further edits may be blocked.
    pub(super) async fn edit_settings(&mut self, edit: Edit) -> Result<()> {
        if let Some(reason) = &self.blocked {
            self.emit(UiCommand::SettingsBlocked(reason.clone()));
            return Ok(());
        }
        if let Err(error) = self.apply_settings(edit).await {
            let fields = self.settings_fields();
            if error.is::<UncertainSettings>() {
                logging::log_warn(
                    "session",
                    "settings_edit_failed",
                    fields.reason("uncertain_durability"),
                );
                return Err(error.context(format!("Chat stopped. {RECOVERY}")));
            }
            if error.is::<StaleSettings>() || error.is::<RestoreFailed>() {
                let reason = if error.is::<RestoreFailed>() {
                    "restore_failed"
                } else {
                    "stale"
                };
                logging::log_warn("session", "settings_edit_failed", fields.reason(reason));
                let message = format!("{error:#}. Settings edits blocked. Quit. {RECOVERY}");
                self.blocked = Some(message.clone());
                self.emit(UiCommand::SettingsBlocked(message));
            } else {
                logging::log_warn(
                    "session",
                    "settings_edit_failed",
                    fields.reason("not_applied"),
                );
                self.emit(UiCommand::SettingsError(format!("{error:#}")));
            }
        }
        Ok(())
    }

    fn settings_fields(&self) -> LogFields {
        LogFields::default()
            .detail("path_mode", self.transport_config.path_mode.as_str())
            .detail("temporary_mode", self.temporary_mode.to_string())
    }

    async fn apply_settings(&mut self, edit: Edit) -> Result<()> {
        let saved = self.settings.settings();
        let active = self.transport_config.path_mode;
        let mut mode = active;
        let mut relays = saved.relays().to_vec();
        match edit {
            Edit::Mode(requested) if requested == active => {
                self.emit(UiCommand::ShowStatus(format!(
                    "Transport already {}",
                    active.as_str()
                )));
                return Ok(());
            }
            Edit::Mode(requested) => mode = requested,
            Edit::Enable { url, enabled } => {
                let row = relays
                    .iter_mut()
                    .find(|row| row.url == url)
                    .context("Relay no longer configured")?;
                row.enabled = enabled;
            }
            Edit::Add(url) => relays.push(RelayServer::new(url, RelaySource::User)),
            Edit::Remove(url) => {
                relays.retain(|row| row.url != url || row.source != RelaySource::User)
            }
        }
        if active == mode && relays == saved.relays() {
            return Ok(());
        }
        let saved_mode = if self.temporary_mode {
            saved.mode()
        } else {
            mode
        };
        let candidate = saved.with_policy(saved_mode, relays)?;
        if !candidate.relays().iter().any(|row| row.enabled) {
            ensure!(
                !mode.uses_relay(),
                "The last relay is required by {}. Select direct-only or enable a relay first.",
                mode.as_str()
            );
            ensure!(
                !saved_mode.uses_relay(),
                "The last relay is required by saved {}. Restart without {PATH_MODE_ENV} and save direct-only first.",
                saved_mode.as_str()
            );
        }
        let (rollback, warning) = if candidate == *saved {
            self.settings.verify_current()?;
            (None, None)
        } else {
            let (previous, warning) = self
                .settings
                .save(candidate)
                .context("Could not save settings")?;
            (Some(previous), warning)
        };
        let mut warnings = warning.into_iter().collect::<Vec<_>>();
        let applied = match self.rebuild_transport(mode).await {
            Ok(applied) => applied,
            Err(bind) => {
                let mut message = format!("{bind}. {} remains active.", active.as_str());
                if let Some(previous) = rollback {
                    match self.settings.restore(previous) {
                        Ok(warning) => {
                            message.push_str(" Previous settings restored.");
                            warnings.extend(warning);
                        }
                        Err(restore) => {
                            warnings.insert(0, message);
                            return Err(restore.context(RestoreFailed(warnings.join(" "))));
                        }
                    }
                }
                warnings.insert(0, message);
                anyhow::bail!("{}", warnings.join(" "));
            }
        };
        let event = if active != mode {
            self.emit(UiCommand::TransportModeChanged(mode));
            "transport_mode_applied"
        } else {
            self.emit(UiCommand::RelaysReplaced(relay_views(
                self.settings.settings().relays(),
            )));
            "relay_configuration_applied"
        };
        let fields = self.settings_fields().detail(
            "relay_count",
            self.settings.settings().relays().len().to_string(),
        );
        if let AppliedTransport::PreviousShutdownFailed(error) = applied {
            warnings.push(format!("Previous transport: {error}"));
        }
        if warnings.is_empty() {
            logging::log_event("session", event, fields.status("ok"));
        } else {
            logging::log_warn("session", event, fields.status("warning"));
            self.emit(UiCommand::SettingsError(format!(
                "{} active. {}",
                mode.display_label(),
                warnings.join(" ")
            )));
        }
        Ok(())
    }
}
