//! Both networks use one byte-checked settings writer and revision. Iroh edits
//! own endpoint replacement and rollback. A Nostr withdrawal may commit even
//! when its file edit fails. No discovery edit replaces the chat endpoint.

use super::{
    AppliedTransport, ContactRepository, IrohPathMode, PersistError, SessionRuntime,
    SettingsRevision, UiCommand,
};
use crate::{
    application::{interactive, launch_mode, relay_views},
    domain::{nostr::NostrEdit, relay::IrohEdit},
    logging::{self, LogFields},
    network::chat::PATH_MODE_ENV,
    storage::settings::{StaleSettings, UncertainSettings},
};
use anyhow::{Result, ensure};

const RECOVERY: &str = "Verify config.toml while stopped and restore the intended mode and relays before restarting. The file may contain direct-only, which announces your public peer ID, local addresses and UDP port on the LAN on every launch without an override.";

#[derive(Debug, thiserror::Error)]
#[error("{0} Could not restore previous settings.")]
struct RestoreFailed(String);

/// Pure policy checks produce field names and reasons without URLs. I/O
/// failures must first be projected to a safe cause before being displayed.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct PolicyNotice(String);

fn policy_rejection(error: anyhow::Error) -> PolicyNotice {
    PolicyNotice(error.to_string())
}

#[derive(Debug, thiserror::Error)]
#[error("{WITHDRAWN}")]
struct ConsentWithdrawn;

fn withdrawal(error: &anyhow::Error) -> &'static str {
    if error.is::<ConsentWithdrawn>() {
        WITHDRAWN
    } else {
        ""
    }
}

pub(super) enum Edit {
    Mode(IrohPathMode),
    Iroh(IrohEdit),
    Nostr(NostrEdit),
}

#[derive(Debug, thiserror::Error)]
#[error("Could not verify Nostr permissions. Stop and reopen the profile before retrying.")]
struct UnsafeConsent;

const WITHDRAWN: &str = "Nostr consent withdrawn for affected targets. Review daily checks and publication in Profile. Fresh approval required. Copies already sent may remain.";
const SYNC_RETRY: &str = "Settings directory sync failed. Verified and synced on retry.";
const STALE: &str = "Cannot verify config.toml. The file may have changed externally.";

pub(super) fn fatal(operation: &'static str, error: anyhow::Error) -> anyhow::Error {
    if error.is::<UncertainSettings>() || error.is::<UnsafeConsent>() {
        let cause = if error.is::<UnsafeConsent>() {
            UnsafeConsent.to_string()
        } else {
            "uncertain durability after settings write".into()
        };
        let detail = error
            .downcast_ref::<RestoreFailed>()
            .map(ToString::to_string)
            .unwrap_or_default();
        return anyhow::anyhow!(
            "{operation}: {cause}. {detail} {} Chat stopped. {RECOVERY}",
            withdrawal(&error)
        );
    }
    interactive::failure(
        operation,
        "profile verification failed. Chat stopped. Check local permissions before restarting",
    )(error)
}

fn settings_write(error: anyhow::Error, operation: &'static str) -> anyhow::Error {
    if error.is::<StaleSettings>() || error.is::<UncertainSettings>() {
        return error;
    }
    PolicyNotice(format!(
        "{operation}: {}",
        interactive::cause(&error, "settings write failed")
    ))
    .into()
}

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
        if self.settings.verify_current().is_err() {
            self.block_settings(format!("{STALE} Settings edits blocked. Quit. {RECOVERY}"));
            return false;
        }
        true
    }

    // Publish one terminal result per edit. A delayed second notification
    // could otherwise be mistaken for the outcome of the next edit.
    fn publish_settings(&mut self, warning: Option<String>) {
        self.settings_revision = self.settings_revision.next();
        let saved = self.settings.settings();
        self.emit(UiCommand::SettingsApplied {
            warning,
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
                let cause = error
                    .downcast_ref::<RestoreFailed>()
                    .map_or_else(|| STALE.to_owned(), ToString::to_string);
                let message = format!(
                    "{cause} {} Settings edits blocked. Quit. {RECOVERY}",
                    withdrawal(&error)
                );
                self.block_settings(message);
            } else {
                logging::log_warn(
                    "session",
                    "settings_edit_failed",
                    fields.reason("not_applied"),
                );
                let notice = error
                    .downcast_ref::<PolicyNotice>()
                    .expect("settings errors classified at source");
                let message = if error.is::<ConsentWithdrawn>() {
                    format!("{WITHDRAWN} {notice}")
                } else {
                    notice.to_string()
                };
                self.emit(UiCommand::SettingsError(message));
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
        let next = saved.edit_nostr(edit).map_err(policy_rejection)?;
        let previous = saved.nostr();
        let search = previous.search() != next.search();
        let index = previous.additional_name_index() != next.additional_name_index();
        let publish = previous.publication_relays().ne(next.publication_relays());
        let hints = super::profile::hints(previous) != super::profile::hints(&next);
        if search || index {
            self.refresh.cancel();
            self.invalidate_friend("Search destinations changed. Review destinations again");
        }
        self.invalidate_profile(hints, publish || search);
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
                return Err(PolicyNotice(
                    "Nostr settings unchanged. Could not update Nostr permissions. Check Profile."
                        .into(),
                )
                .into());
            }
            Ok(saved) => saved,
        };
        if saved.withdrawn && search {
            self.contacts
                .reconcile_profiles(self.repository.book())
                .map_err(|_| UnsafeConsent)?;
            self.publish_contacts();
        }
        self.refresh_profile().map_err(|_| UnsafeConsent)?;
        let warning = saved.file.map_err(|error| {
            let error = settings_write(error, "Could not save Nostr policy");
            if saved.withdrawn {
                error.context(ConsentWithdrawn)
            } else {
                error
            }
        })?;
        let warning = (saved.withdrawn || warning.is_some()).then(|| {
            let messages = saved
                .withdrawn
                .then_some(WITHDRAWN)
                .into_iter()
                .chain(warning.map(|_| SYNC_RETRY))
                .collect::<Vec<_>>();
            messages.join(" ")
        });
        self.publish_settings(warning);
        Ok(())
    }

    async fn apply_settings(&mut self, edit: Edit) -> Result<()> {
        let saved = self.settings.settings();
        let active = self.transport_config.path_mode;
        let (mode, candidate) = match edit {
            Edit::Mode(requested) if requested == active => {
                self.publish_settings(None);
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
                    saved
                        .with_policy(saved_mode, saved.relays().to_vec())
                        .map_err(policy_rejection)?,
                )
            }
            Edit::Iroh(edit) => (active, saved.edit_iroh(edit).map_err(policy_rejection)?),
            Edit::Nostr(edit) => return self.apply_nostr(edit),
        };
        let saved_mode = candidate.mode();
        if !candidate.relays().iter().any(|row| row.enabled) {
            ensure!(
                !mode.uses_relay(),
                PolicyNotice(format!(
                    "The last relay is required by {}. Select direct-only or enable a relay first.",
                    mode.as_str()
                ))
            );
            ensure!(
                !saved_mode.uses_relay(),
                PolicyNotice(format!(
                    "The last relay is required by saved {}. Restart without {PATH_MODE_ENV} and save direct-only first.",
                    saved_mode.as_str()
                ))
            );
        }
        let (rollback, warning) = if candidate == *saved {
            self.settings.verify_current()?;
            (None, None)
        } else {
            let (previous, warning) = self
                .settings
                .save(candidate)
                .map_err(|error| settings_write(error, "Could not save settings"))?;
            (Some(previous), warning)
        };
        let mut warnings = warning
            .map(|_| SYNC_RETRY.to_owned())
            .into_iter()
            .collect::<Vec<_>>();
        let applied = match self.rebuild_transport(mode).await {
            Ok(applied) => applied,
            Err(bind) => {
                logging::log_warn(
                    "session",
                    "transport_rebuild_failed",
                    self.settings_fields().error(&bind),
                );
                let mut message = format!(
                    "Iroh: {}. {} remains active.",
                    interactive::transport(&bind),
                    active.as_str()
                );
                if let Some(previous) = rollback {
                    match self.settings.restore(previous) {
                        Ok(warning) => {
                            message.push_str(" Previous settings restored.");
                            warnings.extend(warning.map(|_| SYNC_RETRY.to_owned()));
                        }
                        Err(restore) => {
                            warnings.insert(0, message);
                            warnings.push(interactive::cause(&restore, "settings write failed"));
                            return Err(restore.context(RestoreFailed(warnings.join(" "))));
                        }
                    }
                }
                warnings.insert(0, message);
                return Err(PolicyNotice(warnings.join(" ")).into());
            }
        };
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
                interactive::transport(&error)
            ));
        }
        let warning = if warnings.is_empty() {
            logging::log_event("session", event, fields.status("ok"));
            None
        } else {
            logging::log_warn("session", event, fields.status("warning"));
            Some(format!(
                "{} active. {}",
                mode.display_label(),
                warnings.join(" ")
            ))
        };
        self.publish_settings(warning);
        Ok(())
    }
}
