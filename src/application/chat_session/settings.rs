//! Both networks use one byte-checked settings writer and revision. Iroh edits
//! own endpoint replacement and rollback. A Nostr withdrawal may commit even
//! when its file edit fails. No discovery edit replaces the chat endpoint.

use super::{
    AppliedTransport, ContactRepository, IrohPathMode, PersistError, SessionRuntime,
    SettingsRevision, UiCommand,
};
use crate::{
    application::{launch_mode, relay_views},
    domain::{nostr::NostrEdit, relay::IrohEdit},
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
    Iroh(IrohEdit),
    Nostr(NostrEdit),
}

#[derive(Debug, thiserror::Error)]
#[error("Could not verify publication permissions. Stop and reopen the profile before retrying.")]
struct UnsafeConsent;

const WITHDRAWN: &str = "Publication consent withdrawn for removed targets. Fresh approval required. Copies already sent may remain.";

impl<R: ContactRepository> SessionRuntime<R> {
    fn block_settings(&mut self, message: String) {
        self.blocked = Some(message.clone());
        self.invalidate_friend("Settings unavailable. Search paused until restart");
        self.pause_profile();
        self.emit(UiCommand::SettingsBlocked(message));
    }

    pub(super) fn settings_available(&mut self) -> bool {
        if self.blocked.is_some() {
            return false;
        }
        if let Err(error) = self.settings.verify_current() {
            self.block_settings(format!(
                "{error:#}. Settings edits blocked. Quit. {RECOVERY}"
            ));
            return false;
        }
        true
    }

    fn publish_settings(&mut self) {
        self.settings_revision = self.settings_revision.next();
        let saved = self.settings.settings();
        self.emit(UiCommand::SettingsApplied {
            revision: self.settings_revision,
            relays: relay_views(saved.relays()),
            nostr: saved.nostr().clone(),
            transport_mode: launch_mode(
                self.temporary_mode
                    .then_some(self.transport_config.path_mode),
                saved.mode(),
            ),
        });
    }

    /// An unresolved durability error stops the event loop and propagates through
    /// session shutdown after terminal restoration. Other errors stay visible in
    /// the running UI, including the reason further edits may be blocked.
    pub(super) async fn edit_settings(
        &mut self,
        revision: SettingsRevision,
        edit: Edit,
    ) -> Result<()> {
        if let Some(reason) = &self.blocked {
            self.emit(UiCommand::SettingsBlocked(reason.clone()));
            return Ok(());
        }
        if !self.settings_available() {
            return Ok(());
        }
        if revision != self.settings_revision {
            self.emit(UiCommand::SettingsError(
                "Settings changed. Review the current rows and try again.".into(),
            ));
            return Ok(());
        }
        if let Err(error) = self.apply_settings(edit).await {
            let fields = self.settings_fields();
            if error.is::<UncertainSettings>() || error.is::<UnsafeConsent>() {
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
                self.block_settings(message);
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

    fn apply_nostr(&mut self, edit: NostrEdit) -> Result<()> {
        let saved = self.settings.settings();
        let next = saved.edit_nostr(edit)?;
        let previous = saved.nostr();
        let search = previous.search() != next.search();
        let publish = previous.publication_relays().ne(next.publication_relays());
        let hints = super::profile::hints(previous) != super::profile::hints(&next);
        if search {
            self.invalidate_friend("Search destinations changed. Review destinations again");
        }
        self.invalidate_profile(hints, publish);
        let result = self
            .repository
            .book()
            .save_session_nostr(&mut self.settings, next);
        let saved = match result {
            Err(PersistError::Stop(_)) => return Err(UnsafeConsent.into()),
            Err(PersistError::Unchanged(error)) => {
                self.refresh_profile().map_err(|_| UnsafeConsent)?;
                if error.is::<StaleSettings>() {
                    return Err(error);
                }
                anyhow::bail!(
                    "Nostr settings unchanged. Could not update publication permissions. Check Profile."
                );
            }
            Ok(saved) => saved,
        };
        self.refresh_profile().map_err(|_| UnsafeConsent)?;
        let warning = if saved.withdrawn {
            saved.file.context(WITHDRAWN)?
        } else {
            saved.file?
        };
        self.publish_settings();
        if saved.withdrawn || warning.is_some() {
            let messages = saved
                .withdrawn
                .then_some(WITHDRAWN)
                .into_iter()
                .chain(warning.as_deref())
                .collect::<Vec<_>>();
            self.emit(UiCommand::SettingsError(messages.join(" ")));
        }
        Ok(())
    }

    async fn apply_settings(&mut self, edit: Edit) -> Result<()> {
        let saved = self.settings.settings();
        let active = self.transport_config.path_mode;
        let (mode, candidate) = match edit {
            Edit::Mode(requested) if requested == active => {
                self.publish_settings();
                self.emit(UiCommand::ShowStatus(format!(
                    "Transport already {}",
                    active.as_str()
                )));
                return Ok(());
            }
            Edit::Mode(requested) => {
                let saved_mode = if self.temporary_mode {
                    saved.mode()
                } else {
                    requested
                };
                (
                    requested,
                    saved.with_policy(saved_mode, saved.relays().to_vec())?,
                )
            }
            Edit::Iroh(edit) => (active, saved.edit_iroh(edit)?),
            Edit::Nostr(edit) => return self.apply_nostr(edit),
        };
        let saved_mode = candidate.mode();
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
                let mut message = format!(
                    "Iroh: {}. {} remains active.",
                    logging::safe_diagnostic(bind.to_string()),
                    active.as_str()
                );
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
        self.publish_settings();
        let event = if active != mode {
            "transport_mode_applied"
        } else {
            "relay_configuration_applied"
        };
        let fields = self.settings_fields().detail(
            "relay_count",
            self.settings.settings().relays().len().to_string(),
        );
        if let AppliedTransport::PreviousShutdownFailed(error) = applied {
            warnings.push(format!(
                "Previous Iroh transport: {}",
                logging::safe_diagnostic(error.to_string())
            ));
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
