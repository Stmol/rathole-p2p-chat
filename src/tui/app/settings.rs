//! Settings are never optimistic. The current snapshot is replaced only by
//! the session writer. Both editors close on replacement or divergence.
use super::{
    Action, IrohEdit, MenuAction, NostrEdit, Overlay, RelaySource, SettingsError, SettingsRevision,
    TextEditor, TransportMode, TuiApp, UiEffect, profile,
};
use crate::{
    domain::nostr::{MAX_RELAYS, NostrPolicy, Relay},
    network::chat::validate_relay_url,
    tui::components::{
        form::Viewport,
        settings::SettingsProps,
        state::settings::{Network, Page, SettingsState},
    },
};

impl TuiApp {
    pub(crate) fn settings_props(&self) -> Option<SettingsProps<'_>> {
        if self.overlay.settings_error.is_some() {
            return None;
        }
        Some(SettingsProps {
            state: self.overlay.settings.as_ref()?,
            nostr: &self.data.nostr,
            mode: self.data.transport_mode,
        })
    }

    pub(crate) fn settings_rendered(&mut self, view: Viewport) {
        let state = self.overlay.settings.as_mut().expect("rendered settings");
        state.viewport = Some(view);
        state.scroll = Some(view.offset);
    }

    pub(super) fn dismiss_settings(&mut self) {
        self.overlay.applying_settings = false;
        self.overlay.settings = None;
        if self
            .overlay
            .overlay
            .as_ref()
            .is_some_and(Overlay::edits_settings)
        {
            self.overlay.overlay = None;
        }
    }

    pub(super) fn can_edit_settings(&mut self) -> bool {
        if let TransportMode::Blocked(active) = self.data.transport_mode {
            self.overlay.settings_error = Some(SettingsError {
                message: format!(
                    "Active mode: {}. Saved mode unknown.\nIroh and Nostr edits blocked.\nClose Rathole, verify or restore config.toml and restart.",
                    active.as_str()
                ),
                scroll: 0,
            });
            return false;
        }
        if self.overlay.applying_settings {
            self.status = Some("Waiting for settings result".into());
            return false;
        }
        true
    }

    pub(super) fn open_settings(&mut self, action: MenuAction, revision: SettingsRevision) {
        if !self.can_edit_settings() {
            return;
        }
        let page = match action {
            MenuAction::Nostr => Page::Discovery,
            MenuAction::AddRelay => Page::Entry(Network::Iroh, TextEditor::default()),
            MenuAction::SetTransportMode(mode) => Page::Mode(mode),
            MenuAction::ToggleRelay(index) => {
                let row = &self.data.relays[index];
                Page::Iroh(
                    IrohEdit::Enable {
                        index,
                        enabled: !row.enabled,
                    },
                    row.origin.clone(),
                )
            }
            MenuAction::RemoveRelay(index) => Page::Iroh(
                IrohEdit::Remove { index },
                self.data.relays[index].origin.clone(),
            ),
            _ => unreachable!("network settings menu actions only"),
        };
        self.overlay.overlay = None;
        self.overlay.settings = Some(SettingsState::new(revision, page));
    }

    pub(super) fn update_settings(&mut self, action: Action) {
        let state = self.overlay.settings.as_mut().expect("open settings");
        if action == Action::CloseOverlay {
            self.overlay.settings = None;
            return;
        }
        let revision = state.revision;
        let index = state.selected;
        let rows = self.data.nostr.rows();
        let visible = state.viewport.is_some_and(|view| view.enabled);
        let next = match (&mut state.page, action) {
            (Page::Discovery, Action::Navigate(delta)) if !rows.is_empty() => {
                let count = isize::try_from(rows.len()).unwrap();
                state.selected = usize::try_from(
                    (isize::try_from(index).unwrap() + isize::from(delta)).rem_euclid(count),
                )
                .unwrap();
                state.viewport = None;
                state.scroll = None;
                return;
            }
            (_, action @ (Action::Navigate(delta) | Action::Page(delta))) => {
                if let Some(view) = state.viewport {
                    state.scroll = Some(view.advance(delta, matches!(action, Action::Page(_))));
                }
                return;
            }
            (Page::Discovery, Action::AddRelay) => {
                if rows.len() == MAX_RELAYS {
                    Page::Invalid(
                        Network::Nostr,
                        format!("At most {MAX_RELAYS} relays, including disabled rows."),
                    )
                } else {
                    Page::Entry(Network::Nostr, TextEditor::default())
                }
            }
            (Page::Discovery, action) if visible => {
                let row = &rows[index];
                let edit = match action {
                    Action::ToggleSearch => NostrEdit::Search {
                        index,
                        enabled: !row.search,
                    },
                    Action::TogglePublish => NostrEdit::Publish {
                        index,
                        enabled: !row.publish,
                    },
                    Action::RemoveRelay if row.source == RelaySource::User => {
                        NostrEdit::Remove { index }
                    }
                    _ => return,
                };
                Page::Nostr(edit, row.relay().as_str().into())
            }
            (Page::Entry(network, editor), Action::Activate) => {
                preview(*network, editor.text(), &self.data.nostr)
            }
            (Page::Entry(network, editor), action) => {
                if profile::edit_text(editor, action).is_err()
                    || editor.text().chars().any(char::is_control)
                {
                    Page::Invalid(*network, "Control or secret input discarded.".into())
                } else {
                    return;
                }
            }
            (_, Action::ConfirmReview) if visible => {
                let effect = match self
                    .overlay
                    .settings
                    .take()
                    .expect("reviewed settings")
                    .page
                {
                    Page::Mode(mode) => UiEffect::SetTransportMode { revision, mode },
                    Page::Iroh(edit, _) => UiEffect::EditIroh { revision, edit },
                    Page::Nostr(edit, _) => UiEffect::EditNostr { revision, edit },
                    _ => unreachable!("only visible reviews are actionable"),
                };
                self.overlay.applying_settings = true;
                self.pending_effect = Some(effect);
                return;
            }
            _ => return,
        };
        *state = SettingsState::new(revision, next);
    }
}

fn preview(network: Network, input: &str, policy: &NostrPolicy) -> Page {
    let invalid = |message: String| Page::Invalid(network, message);
    if input.is_empty() {
        return invalid("Relay URL must not be empty".into());
    }
    match network {
        Network::Iroh => match validate_relay_url(input) {
            Ok(url) => Page::Iroh(
                IrohEdit::Add(input.into()),
                url.origin().ascii_serialization(),
            ),
            Err(reason) => invalid(reason),
        },
        Network::Nostr => match Relay::saved(input) {
            Ok(relay) if policy.rows().iter().any(|row| row.relay() == &relay) => {
                invalid("Duplicate Nostr relay".into())
            }
            Ok(relay) => Page::Nostr(NostrEdit::Add(input.into()), relay.as_str().into()),
            Err(reason) => invalid(reason.to_string()),
        },
    }
}

#[cfg(test)]
mod tests;
