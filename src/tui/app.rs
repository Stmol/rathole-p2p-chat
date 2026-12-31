//! Central TUI state machine and the typed command/effect boundary.
//!
//! [`TuiApp`] owns the shared `TuiData`, focus, overlay state, drafts, scroll
//! offsets, and the selected UI configuration. It is the only component that
//! applies [`UiCommand`] values to shared data; renderers receive immutable
//! props and leave work to the application layer as [`UiEffect`] values.

use std::time::Instant;

use crate::domain::{
    connection::{ContactConnectionState, ContactRecovery, SelectedPath},
    identity::PeerId,
    relay::RelaySource,
};
use crate::logging::{self, LogFields};
use crate::network::chat::IrohPathMode;
use crate::network::identity::parse_endpoint_id;
use crate::protocol::MessageId;

use super::{
    action::{Action, ChatMode, Panel, SidebarTab},
    components::{
        editor::TextEditor,
        overlay::{ContextMenu, MenuAction, Overlay, transport_menu_label},
        props::{
            self, ChatProps, DetailsProps, FooterProps, InputContext, OverlayProps, SidebarProps,
        },
        state::{
            CONNECTING_FRAME_COUNT, ChatState, DetailsState, Drafts, OverlayState, SettingsError,
            SidebarState,
        },
    },
    config::UiConfig,
    model::{
        ContactId, ContactView, DeliveryState, MessageSender, MessageView, RelayView,
        TransportMode, TuiData, utc_time_label,
    },
};

/// Work the TUI asks the application or session layer to perform.
///
/// Effects are produced by state transitions and dispatched once by the outer
/// event loop, so rendering itself stays free of side effects.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum UiEffect {
    /// Persists a validated new contact before it appears in the list.
    PersistContact(PeerId),
    /// Removes a contact from storage and the live allowlist.
    RemoveContact(PeerId),
    /// Requests an immediate reconnect attempt for one contact.
    RetryContact(PeerId),
    /// Applies a new transport mode, rebuilding the endpoint when it changes.
    SetTransportMode(IrohPathMode),
    /// Enables or disables one configured relay, addressed by URL.
    SetRelayEnabled {
        url: String,
        enabled: bool,
    },
    /// Adds a user relay after validation.
    AddRelay {
        url: String,
    },
    /// Removes a user relay.
    RemoveRelay {
        url: String,
    },
    CopyText(String),
    SendText {
        peer_id: PeerId,
        body: String,
    },
}

/// Update from the application or session layer that the TUI applies centrally.
///
/// Commands are the only path by which shared `TuiData` changes, so the TUI
/// cannot observe a partially applied session update.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum UiCommand {
    /// Adds a contact row after persistence succeeded.
    ContactAdded(ContactView),
    /// Reports that the contact already existed and was not rewritten.
    ContactAlreadyExists(PeerId),
    /// Removes a contact row and its local presentation state.
    ContactRemoved(PeerId),
    /// Clears one in-memory transcript.
    ClearChat(ContactId),
    /// Shows a transient status message in the footer.
    ShowStatus(String),
    /// A settings failure or recovery warning requiring explicit dismissal.
    SettingsError(String),
    /// The saved policy is no longer known and cannot be edited in this session.
    SettingsBlocked(String),
    /// Replaces the displayed relay rows after a configuration change.
    RelaysReplaced(Vec<RelayView>),
    /// Reports the transport mode the endpoint is actually bound with.
    TransportModeChanged(IrohPathMode),
    OutgoingQueued {
        peer_id: PeerId,
        message_id: MessageId,
        sent_at_unix_ms: i64,
        body: String,
    },
    OutgoingSettled {
        peer_id: PeerId,
        message_id: MessageId,
        delivery: DeliveryState,
    },
    SendRejected {
        peer_id: PeerId,
        message: String,
    },
    IncomingMessage {
        peer_id: PeerId,
        message_id: MessageId,
        sent_at_unix_ms: i64,
        body: String,
    },
    PeerConnectionStateChanged {
        peer_id: PeerId,
        state: ContactConnectionState,
        selected_path: SelectedPath,
        connected_since: Option<Instant>,
        recovery: ContactRecovery,
    },
}

/// Mutable TUI application state and the component composition boundary.
///
/// Holds both the shared application data and the local presentation state that
/// per-frame renderers receive as immutable props.
#[derive(Debug)]
pub struct TuiApp {
    /// Set by the quit action and read by the outer event loop.
    pub should_quit: bool,
    /// Panel that owns keyboard focus.
    pub focus: Panel,
    /// Shared application-facing rows and transcripts.
    pub data: TuiData,
    /// Immutable presentation preset used by every renderer.
    config: UiConfig,
    /// Transient footer status text.
    status: Option<String>,
    /// One effect waiting to be dispatched by the outer TUI loop.
    pending_effect: Option<UiEffect>,
    /// Sidebar-local selection and animation state.
    sidebar: SidebarState,
    /// Chat-local drafts, scroll positions, and send guards.
    chat: ChatState,
    /// Details-local scroll state.
    details: DetailsState,
    /// Modal and menu state.
    overlay: OverlayState,
}

impl TuiApp {
    pub(crate) fn new(data: TuiData, config: UiConfig) -> Self {
        Self {
            should_quit: false,
            focus: Panel::List,
            data,
            config,
            status: None,
            pending_effect: None,
            sidebar: SidebarState::default(),
            chat: ChatState::default(),
            details: DetailsState::default(),
            overlay: OverlayState::default(),
        }
    }

    #[cfg(test)]
    pub(crate) fn demo() -> Self {
        use crate::network::identity::peer_id_from_secret;

        Self::new(
            TuiData {
                own_peer_id: peer_id_from_secret(&iroh::SecretKey::from_bytes(&[1; 32])),
                own_account_id: crate::tui::tests::account_id(),
                contacts: Vec::new(),
                relays: Vec::new(),
                transport_mode: TransportMode::Saved(IrohPathMode::Auto),
                chats: Default::default(),
            },
            UiConfig::default(),
        )
    }

    pub(crate) fn config(&self) -> &UiConfig {
        &self.config
    }

    #[cfg(test)]
    pub(crate) fn status(&self) -> Option<&str> {
        self.status.as_deref()
    }

    pub(crate) fn take_effect(&mut self) -> Option<UiEffect> {
        self.pending_effect.take()
    }

    pub(crate) fn open_add_contact(&mut self) {
        self.overlay.overlay = Some(Overlay::AddContact {
            editor: TextEditor::default(),
            error: None,
        });
    }

    pub(crate) fn show_identity(&mut self) {
        self.overlay.overlay = Some(Overlay::Identity {
            peer_id: self.data.own_peer_id.clone(),
            account_id: self.data.own_account_id,
        });
    }

    fn copy_own_peer_id(&mut self) {
        self.pending_effect = Some(UiEffect::CopyText(
            self.data.own_peer_id.as_str().to_owned(),
        ));
        self.overlay.overlay = None;
    }

    pub(crate) fn input_context(&self) -> InputContext {
        InputContext {
            focus: self.focus,
            chat_mode: self.chat.mode,
            overlay_open: self.overlay_open(),
            overlay_text_entry: self.overlay.settings_error.is_none()
                && matches!(
                    self.overlay.overlay,
                    Some(Overlay::AddContact { .. }) | Some(Overlay::AddRelay { .. })
                ),
        }
    }

    pub(crate) fn sidebar_props(&self) -> SidebarProps<'_> {
        let selected = match self.sidebar.tab {
            SidebarTab::Contacts => self.clamped_contact_index(),
            SidebarTab::Relays => self.clamped_relay_index(),
        };
        SidebarProps {
            focused: self.focus == Panel::List,
            tab: self.sidebar.tab,
            contacts: &self.data.contacts,
            relays: &self.data.relays,
            transport_mode: self.data.transport_mode,
            selected,
            connecting_frame: self.sidebar.connecting_frame,
        }
    }

    pub(crate) fn chat_props(&self) -> ChatProps<'_> {
        let contact = self.active_contact();
        let id = contact.map(|contact| contact.id());
        let messages = id
            .as_ref()
            .and_then(|id| self.data.chats.get(id))
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let editor = id
            .as_ref()
            .and_then(|id| self.chat.drafts.get(id))
            .map(Drafts::visible);
        let draft = editor.map(TextEditor::text).unwrap_or("");
        let cursor = editor
            .map(TextEditor::cursor)
            .unwrap_or(0)
            .min(draft.chars().count());
        let scroll_offset = id
            .as_ref()
            .and_then(|id| self.chat.scroll.get(id).copied())
            .unwrap_or(0);
        ChatProps {
            focused: self.focus == Panel::Chat,
            mode: self.chat.mode,
            cursor_visible: self.chat.cursor_visible,
            contact,
            messages,
            draft,
            cursor,
            scroll_offset,
        }
    }

    pub(crate) fn details_props(&self) -> DetailsProps<'_> {
        let scroll = match self.sidebar.tab {
            SidebarTab::Contacts => self.details.contacts_scroll,
            SidebarTab::Relays => self.details.relays_scroll,
        };
        let contact = self.active_contact();
        let connected_for = contact.and_then(|contact| {
            contact
                .connected_since
                .map(|since| Instant::now().saturating_duration_since(since))
        });
        DetailsProps {
            focused: self.focus == Panel::Details,
            tab: self.sidebar.tab,
            contact,
            relay: self.active_relay(),
            transport_mode: self.data.transport_mode,
            connected_for,
            scroll,
        }
    }

    pub(crate) fn footer_props(&self) -> FooterProps<'_> {
        let draft_hint = || {
            if self.focus != Panel::Chat
                || self.chat.mode != ChatMode::Insert
                || self.overlay_open()
            {
                return None;
            }
            let drafts = self.chat.drafts.get(&self.active_contact()?.peer_id)?;
            if drafts.has_saved() {
                Some("Ctrl+R Switch drafts  Enter Send")
            } else if drafts.pending() {
                Some("Waiting for queue admission")
            } else {
                None
            }
        };
        FooterProps {
            focus: self.focus,
            chat_mode: self.chat.mode,
            status: self.status.as_deref().or_else(draft_hint),
        }
    }

    pub(crate) fn overlay_props(&self) -> OverlayProps<'_> {
        OverlayProps {
            focus: self.focus,
            sidebar_tab: self.sidebar.tab,
            transport_mode: self.data.transport_mode,
            overlay: self.overlay.overlay.as_ref(),
        }
    }

    pub(crate) fn overlay_open(&self) -> bool {
        self.overlay.overlay.is_some() || self.overlay.settings_error.is_some()
    }

    pub(crate) fn settings_error(&self) -> Option<&SettingsError> {
        self.overlay.settings_error.as_ref()
    }

    pub fn update(&mut self, action: Action) {
        if !matches!(action, Action::Noop | Action::SubmitDraft) {
            self.status = None;
        }
        if action == Action::Quit {
            self.should_quit = true;
            return;
        }
        if let Some(error) = &mut self.overlay.settings_error {
            match action {
                Action::Navigate(delta) => error.scroll = error.scroll.saturating_add_signed(delta),
                Action::CloseOverlay => self.overlay.settings_error = None,
                _ => {}
            }
            return;
        }
        if self.overlay.overlay.is_some() {
            self.update_overlay(action);
            return;
        }
        match action {
            Action::Quit => self.should_quit = true,
            Action::FocusNext => self.set_focus(self.focus.next()),
            Action::FocusPrevious => self.set_focus(self.focus.previous()),
            Action::FocusList => self.set_focus(Panel::List),
            Action::SelectSidebarTab(tab) => {
                self.sidebar.tab = tab;
                self.details_reset();
            }
            Action::Navigate(delta) => self.navigate(delta),
            Action::Page(delta) => self.page(delta),
            Action::OpenContextMenu => self.open_context_menu(),
            Action::EnterInsert if self.active_contact().is_some() => {
                self.chat.mode = ChatMode::Insert;
                self.edit_active_chat(TextEditor::move_to_end);
                self.chat.cursor_visible = true;
            }
            Action::ExitInsert => self.chat.mode = ChatMode::Normal,
            Action::InsertChar(ch) if self.chat.mode == ChatMode::Insert => {
                self.edit_active_chat(|editor| editor.insert(ch));
                self.chat.cursor_visible = true;
            }
            Action::Paste(text) if self.chat.mode == ChatMode::Insert => {
                self.edit_active_chat(|editor| editor.paste(&text));
                self.chat.cursor_visible = true;
            }
            Action::Backspace if self.chat.mode == ChatMode::Insert => {
                self.edit_active_chat(TextEditor::backspace)
            }
            Action::Delete if self.chat.mode == ChatMode::Insert => {
                self.edit_active_chat(TextEditor::delete)
            }
            Action::MoveCursor(delta) if self.chat.mode == ChatMode::Insert => {
                self.edit_active_chat(|editor| editor.move_cursor(delta));
                self.chat.cursor_visible = true;
            }
            Action::MoveCursorToStart if self.chat.mode == ChatMode::Insert => {
                self.edit_active_chat(TextEditor::move_to_start);
                self.chat.cursor_visible = true;
            }
            Action::MoveCursorToEnd if self.chat.mode == ChatMode::Insert => {
                self.edit_active_chat(TextEditor::move_to_end);
                self.chat.cursor_visible = true;
            }
            Action::SwitchDraft if self.chat.mode == ChatMode::Insert => {
                if let Some(id) = self.active_id()
                    && let Some(drafts) = self.chat.drafts.get_mut(&id)
                {
                    drafts.switch();
                    self.chat.cursor_visible = true;
                }
            }
            Action::SubmitDraft if !self.chat_props().draft.is_empty() => self.submit_draft(),
            _ => {}
        }
    }

    pub fn toggle_cursor_blink(&mut self) {
        self.chat.cursor_visible =
            if self.focus == Panel::Chat && self.chat.mode == ChatMode::Insert {
                !self.chat.cursor_visible
            } else {
                true
            };
    }

    pub(crate) fn advance_connecting_animation(&mut self) {
        if self
            .data
            .contacts
            .iter()
            .any(|contact| contact.connection_state == ContactConnectionState::Connecting)
        {
            self.sidebar.connecting_frame =
                (self.sidebar.connecting_frame + 1) % CONNECTING_FRAME_COUNT;
        }
    }

    fn set_focus(&mut self, focus: Panel) {
        self.focus = focus;
        if focus != Panel::Chat {
            self.chat.mode = ChatMode::Normal;
        }
    }

    fn active_contact(&self) -> Option<&ContactView> {
        props::selected_contact(&self.data, self.sidebar.contact_index)
    }

    fn active_relay(&self) -> Option<&super::model::RelayView> {
        props::selected_relay(&self.data, self.sidebar.relay_index)
    }

    fn clamped_contact_index(&self) -> usize {
        self.sidebar
            .contact_index
            .min(self.data.contacts.len().saturating_sub(1))
    }

    fn clamped_relay_index(&self) -> usize {
        self.sidebar
            .relay_index
            .min(self.data.relays.len().saturating_sub(1))
    }

    /// Keeps relay selection and scroll valid after the relay list changes.
    ///
    /// Called whenever the application layer replaces the relay rows, including
    /// after a removal that shortens the list.
    fn clamp_relay_selection(&mut self) {
        self.sidebar.relay_index = self.clamped_relay_index();
        self.details.relays_scroll = 0;
    }

    fn active_id(&self) -> Option<ContactId> {
        self.active_contact().map(|contact| contact.id())
    }

    fn details_reset(&mut self) {
        self.set_details_scroll(0);
    }

    pub(crate) fn set_rendered_scroll(&mut self, offset: u16) {
        if let Some(error) = &mut self.overlay.settings_error {
            error.scroll = offset;
        } else {
            self.set_details_scroll(offset);
        }
    }

    fn set_details_scroll(&mut self, offset: u16) {
        match self.sidebar.tab {
            SidebarTab::Contacts => self.details.contacts_scroll = offset,
            SidebarTab::Relays => self.details.relays_scroll = offset,
        }
    }

    fn active_editor_mut(&mut self) -> Option<&mut TextEditor> {
        let id = self.active_id()?;
        Some(self.chat.drafts.entry(id).or_default().editor())
    }

    fn edit_active_chat(&mut self, mutate: impl FnOnce(&mut TextEditor)) {
        if let Some(editor) = self.active_editor_mut() {
            mutate(editor);
        }
    }

    fn navigate(&mut self, delta: i16) {
        match self.focus {
            Panel::List => match self.sidebar.tab {
                SidebarTab::Contacts => {
                    self.sidebar.contact_index = move_index(
                        self.clamped_contact_index(),
                        delta,
                        self.data.contacts.len(),
                    );
                    self.clear_unread_for_selected_contact();
                    self.details_reset();
                }
                SidebarTab::Relays => {
                    self.sidebar.relay_index =
                        move_index(self.clamped_relay_index(), delta, self.data.relays.len());
                    self.details_reset();
                }
            },
            Panel::Chat => {
                if let Some(id) = self.active_id() {
                    let len = self.data.chats.get(&id).map_or(0, Vec::len);
                    let current = self.chat.scroll.get(&id).copied().unwrap_or(0);
                    self.chat
                        .scroll
                        .insert(id, move_index(current, -delta, len));
                }
            }
            Panel::Details => {
                self.set_details_scroll(self.details_props().scroll.saturating_add_signed(delta));
            }
        }
    }

    fn page(&mut self, delta: i16) {
        if self.focus != Panel::List {
            self.navigate(delta.saturating_mul(5));
        }
    }

    fn open_context_menu(&mut self) {
        let actions = match self.focus {
            Panel::List | Panel::Details => match self.sidebar.tab {
                SidebarTab::Contacts => {
                    let mut actions = vec![
                        (MenuAction::CopyOwnId, "Copy my ID", true),
                        (MenuAction::AddContact, "Add contact", true),
                    ];
                    if let Some(id) = self.active_contact().map(ContactView::id) {
                        let reconnect = MenuAction::Reconnect(id.clone());
                        let reconnectable = Self::menu_action_enabled(&self.data, &reconnect);
                        actions.push((reconnect, "Reconnect", reconnectable));
                        let action = MenuAction::RemoveContact(id);
                        let removable = Self::menu_action_enabled(&self.data, &action);
                        actions.push((action, "Remove contact", removable));
                    }
                    actions.push((MenuAction::ShowIdentity, "My identity", true));
                    Some(actions)
                }
                SidebarTab::Relays => {
                    if let TransportMode::Blocked(active) = self.data.transport_mode {
                        self.overlay.settings_error = Some(SettingsError {
                            message: format!(
                                "Active mode: {}. Saved mode unknown. Settings edits blocked. Close Rathole, verify or restore config.toml and restart.",
                                active.as_str()
                            ),
                            scroll: 0,
                        });
                        return;
                    }
                    let mut actions = Vec::new();
                    // The endpoint-level transport mode lives here because
                    // changing it rebuilds the endpoint that carries relays.
                    for mode in [
                        IrohPathMode::Auto,
                        IrohPathMode::RelayOnly,
                        IrohPathMode::DirectOnly,
                    ] {
                        let action = MenuAction::SetTransportMode(mode);
                        let selectable = Self::menu_action_enabled(&self.data, &action);
                        actions.push((action, transport_menu_label(mode), selectable));
                    }
                    actions.push((MenuAction::AddRelay, "Add relay", true));
                    if let Some(relay) = self.active_relay().map(|relay| {
                        (
                            relay.url.clone(),
                            relay.enabled,
                            MenuAction::RemoveRelay(relay.url.clone()),
                        )
                    }) {
                        let (url, enabled, remove) = relay;
                        actions.push((
                            MenuAction::ToggleRelay(url),
                            if enabled {
                                "Disable relay"
                            } else {
                                "Enable relay"
                            },
                            true,
                        ));
                        let removable = Self::menu_action_enabled(&self.data, &remove);
                        actions.push((remove, "Remove relay", removable));
                    }
                    Some(actions)
                }
            },
            Panel::Chat => {
                let action = self
                    .active_contact()
                    .map(|contact| MenuAction::ClearChat(contact.id()));
                action.map(|action| {
                    let clearable = Self::menu_action_enabled(&self.data, &action);
                    vec![(action, "Clear chat", clearable)]
                })
            }
        };
        if let Some(actions) = actions {
            self.overlay.overlay = Some(Overlay::Context(ContextMenu {
                actions,
                selected: 0,
            }));
        }
    }

    fn menu_action_enabled(data: &TuiData, action: &MenuAction) -> bool {
        match action {
            MenuAction::CopyOwnId
            | MenuAction::ShowIdentity
            | MenuAction::AddContact
            | MenuAction::AddRelay => true,
            MenuAction::SetTransportMode(mode) => data.transport_mode.active() != *mode,
            MenuAction::ToggleRelay(url) => data.relays.iter().any(|relay| &relay.url == url),
            MenuAction::RemoveContact(id) => data
                .contacts
                .iter()
                .find(|contact| &contact.peer_id == id)
                .is_some_and(|contact| {
                    crate::domain::contact::removal_allowed(
                        contact.account_id,
                        contact.connection_state,
                    )
                }),
            MenuAction::Reconnect(id) | MenuAction::ClearChat(id) => data
                .contacts
                .iter()
                .find(|contact| &contact.peer_id == id)
                .is_some_and(|contact| {
                    contact.connection_state != ContactConnectionState::Connecting
                }),
            MenuAction::RemoveRelay(url) => data
                .relays
                .iter()
                .find(|relay| &relay.url == url)
                .is_some_and(|relay| matches!(relay.source, RelaySource::User)),
        }
    }

    fn update_overlay(&mut self, action: Action) {
        if matches!(self.overlay.overlay, Some(Overlay::AddContact { .. })) {
            self.update_add_contact(action);
            return;
        }

        if matches!(self.overlay.overlay, Some(Overlay::AddRelay { .. })) {
            self.update_add_relay(action);
            return;
        }

        match action {
            Action::CloseOverlay => self.overlay.overlay = None,
            Action::Navigate(delta) => match self.overlay.overlay.as_mut() {
                Some(Overlay::Context(menu)) if !menu.actions.is_empty() => {
                    menu.selected = (menu.selected as i16 + delta)
                        .rem_euclid(menu.actions.len() as i16)
                        as usize
                }
                Some(Overlay::Confirm {
                    confirm_selected, ..
                }) => *confirm_selected = !*confirm_selected,
                _ => {}
            },
            Action::Activate => match self.overlay.overlay.clone() {
                Some(Overlay::Identity { .. }) => self.copy_own_peer_id(),
                Some(Overlay::Context(menu)) => {
                    if let Some((action, _, _)) = menu.actions.get(menu.selected).cloned() {
                        if !Self::menu_action_enabled(&self.data, &action) {
                            return;
                        }
                        match action {
                            MenuAction::CopyOwnId => self.copy_own_peer_id(),
                            MenuAction::ShowIdentity => self.show_identity(),
                            MenuAction::AddContact => {
                                self.open_add_contact();
                            }
                            MenuAction::AddRelay => {
                                self.open_add_relay();
                            }
                            MenuAction::SetTransportMode(mode) => {
                                // Switching transport is safe to request directly:
                                // the application reports the new mode only after
                                // the endpoint is actually rebuilt with it.
                                self.pending_effect = Some(UiEffect::SetTransportMode(mode));
                                self.overlay.overlay = None;
                            }
                            MenuAction::Reconnect(_) => {
                                self.apply_menu_action(action);
                                self.overlay.overlay = None;
                            }
                            MenuAction::ToggleRelay(url) => {
                                let enabled = self
                                    .data
                                    .relays
                                    .iter()
                                    .find(|relay| relay.url == url)
                                    .map(|relay| relay.enabled)
                                    .unwrap_or(false);
                                self.pending_effect = Some(UiEffect::SetRelayEnabled {
                                    url,
                                    enabled: !enabled,
                                });
                                self.overlay.overlay = None;
                            }
                            MenuAction::RemoveRelay(url) => {
                                self.pending_effect = Some(UiEffect::RemoveRelay { url });
                                self.overlay.overlay = None;
                            }
                            other => {
                                self.overlay.overlay = Some(Overlay::Confirm {
                                    action: other,
                                    confirm_selected: false,
                                })
                            }
                        }
                    }
                }
                Some(Overlay::Confirm {
                    action,
                    confirm_selected: true,
                }) => {
                    if Self::menu_action_enabled(&self.data, &action) {
                        self.apply_menu_action(action);
                    }
                    self.overlay.overlay = None;
                }
                Some(Overlay::Confirm { .. }) => self.overlay.overlay = None,
                _ => {}
            },
            _ => {}
        }
    }

    fn update_add_contact(&mut self, action: Action) {
        match action {
            Action::CloseOverlay => self.overlay.overlay = None,
            Action::InsertChar(ch) => self.edit_add_contact(|editor| editor.insert(ch)),
            Action::Paste(text) => self.edit_add_contact(|editor| editor.paste(&text)),
            Action::Backspace => self.edit_add_contact(TextEditor::backspace),
            Action::Delete => self.edit_add_contact(TextEditor::delete),
            Action::MoveCursor(delta) => self.edit_add_contact(|editor| editor.move_cursor(delta)),
            Action::MoveCursorToStart => self.edit_add_contact(TextEditor::move_to_start),
            Action::MoveCursorToEnd => self.edit_add_contact(TextEditor::move_to_end),
            Action::Activate => self.submit_add_contact(),
            _ => {}
        }
    }

    fn edit_add_contact(&mut self, mutate: impl FnOnce(&mut TextEditor)) {
        if let Some(Overlay::AddContact { editor, error }) = self.overlay.overlay.as_mut() {
            mutate(editor);
            *error = None;
        }
    }

    fn open_add_relay(&mut self) {
        self.overlay.overlay = Some(Overlay::AddRelay {
            editor: TextEditor::default(),
            error: None,
        });
    }

    fn update_add_relay(&mut self, action: Action) {
        match action {
            Action::CloseOverlay => self.overlay.overlay = None,
            Action::InsertChar(ch) => self.edit_add_relay(|editor| editor.insert(ch)),
            Action::Paste(text) => self.edit_add_relay(|editor| editor.paste(&text)),
            Action::Backspace => self.edit_add_relay(TextEditor::backspace),
            Action::Delete => self.edit_add_relay(TextEditor::delete),
            Action::MoveCursor(delta) => self.edit_add_relay(|editor| editor.move_cursor(delta)),
            Action::MoveCursorToStart => self.edit_add_relay(TextEditor::move_to_start),
            Action::MoveCursorToEnd => self.edit_add_relay(TextEditor::move_to_end),
            Action::Activate => self.submit_add_relay(),
            _ => {}
        }
    }

    fn edit_add_relay(&mut self, mutate: impl FnOnce(&mut TextEditor)) {
        if let Some(Overlay::AddRelay { editor, error }) = self.overlay.overlay.as_mut() {
            mutate(editor);
            *error = None;
        }
    }

    /// Validates the entered relay URL and requests its persistence.
    ///
    /// Validation happens here so the user gets an inline error instead of a
    /// status line, and so the application layer only receives well-formed input.
    /// Valid syntax does not establish reachability.
    fn submit_add_relay(&mut self) {
        let Some(Overlay::AddRelay { editor, .. }) = self.overlay.overlay.clone() else {
            return;
        };
        let text = editor.text().to_owned();
        if text.is_empty() {
            self.set_add_relay_error("Relay URL must not be empty");
            return;
        }
        if let Err(error) = crate::network::chat::parse_public_relay_url(&text) {
            self.set_add_relay_error(&format!("Invalid relay URL: {error}"));
            return;
        }
        self.pending_effect = Some(UiEffect::AddRelay { url: text });
        self.overlay.overlay = None;
    }

    fn set_add_relay_error(&mut self, message: &str) {
        if let Some(Overlay::AddRelay { error, .. }) = self.overlay.overlay.as_mut() {
            *error = Some(message.to_owned());
        }
    }

    fn submit_add_contact(&mut self) {
        let Some(Overlay::AddContact { editor, .. }) = self.overlay.overlay.clone() else {
            return;
        };
        let peer_id = match parse_endpoint_id(editor.text()) {
            Ok(peer_id) => peer_id,
            Err(_) => {
                if let Some(Overlay::AddContact { error, .. }) = self.overlay.overlay.as_mut() {
                    *error = Some("Invalid Iroh EndpointId".to_owned());
                }
                return;
            }
        };

        if peer_id == self.data.own_peer_id {
            self.overlay.overlay = None;
            self.status = Some("You cannot add your own peer ID".to_owned());
            return;
        }

        if let Some(index) = self
            .data
            .contacts
            .iter()
            .position(|contact| contact.peer_id == peer_id)
        {
            self.sidebar.contact_index = index;
            self.sidebar.tab = SidebarTab::Contacts;
            self.details.contacts_scroll = 0;
            self.overlay.overlay = None;
            self.status = Some("Contact already exists".to_owned());
            return;
        }

        self.pending_effect = Some(UiEffect::PersistContact(peer_id));
        self.overlay.overlay = None;
    }

    fn apply_menu_action(&mut self, action: MenuAction) {
        match action {
            MenuAction::RemoveContact(id) => {
                self.pending_effect = Some(UiEffect::RemoveContact(id));
            }
            MenuAction::Reconnect(id) => {
                self.pending_effect = Some(UiEffect::RetryContact(id));
            }
            MenuAction::SetTransportMode(mode) => {
                self.pending_effect = Some(UiEffect::SetTransportMode(mode));
            }
            MenuAction::ToggleRelay(url) => {
                let enabled = self
                    .data
                    .relays
                    .iter()
                    .find(|relay| relay.url == url)
                    .map(|relay| relay.enabled)
                    .unwrap_or(false);
                self.pending_effect = Some(UiEffect::SetRelayEnabled {
                    url,
                    enabled: !enabled,
                });
            }
            MenuAction::RemoveRelay(url) => {
                self.pending_effect = Some(UiEffect::RemoveRelay { url });
            }
            MenuAction::ClearChat(id) => self.apply_command(UiCommand::ClearChat(id)),
            MenuAction::CopyOwnId
            | MenuAction::ShowIdentity
            | MenuAction::AddContact
            | MenuAction::AddRelay => {}
        }
    }

    pub(crate) fn apply_command(&mut self, command: UiCommand) {
        log_ui_command_applied(&command);
        match command {
            UiCommand::ShowStatus(message) => self.status = Some(message),
            UiCommand::SettingsBlocked(message) => {
                self.data.transport_mode =
                    TransportMode::Blocked(self.data.transport_mode.active());
                self.details.relays_scroll = 0;
                if self
                    .overlay
                    .overlay
                    .as_ref()
                    .is_some_and(Overlay::edits_settings)
                {
                    self.overlay.overlay = None;
                }
                self.status = None;
                self.overlay.settings_error = Some(SettingsError { message, scroll: 0 });
            }
            UiCommand::SettingsError(message) => {
                self.status = None;
                self.overlay.settings_error = Some(SettingsError { message, scroll: 0 });
            }
            UiCommand::ContactAdded(contact) => {
                let id = contact.id();
                self.data.contacts.push(contact);
                self.data
                    .contacts
                    .sort_by(|left, right| left.peer_id.as_str().cmp(right.peer_id.as_str()));
                self.select_contact(&id);
            }
            UiCommand::ContactAlreadyExists(peer_id) => {
                self.select_contact(&peer_id);
                self.status = Some("Contact already exists".to_owned());
            }
            UiCommand::ContactRemoved(id) => self.remove_contact_state(&id),
            UiCommand::RelaysReplaced(relays) => {
                self.data.relays = relays;
                self.clamp_relay_selection();
                if let Some(Overlay::Context(menu)) = &self.overlay.overlay
                    && menu.actions.iter().any(|(action, _, _)| {
                        matches!(
                            action,
                            MenuAction::ToggleRelay(_) | MenuAction::RemoveRelay(_)
                        )
                    })
                {
                    self.overlay.overlay = None;
                }
            }
            UiCommand::TransportModeChanged(mode) => {
                let (updated, scope) = match self.data.transport_mode {
                    TransportMode::Saved(_) => (TransportMode::Saved(mode), "Saved"),
                    TransportMode::Temporary { saved, .. } => (
                        TransportMode::Temporary {
                            active: mode,
                            saved,
                        },
                        "Session only",
                    ),
                    TransportMode::Blocked(_) => {
                        unreachable!("session applied a mode while settings were blocked")
                    }
                };
                self.data.transport_mode = updated;
                self.status = Some(format!("{scope}: {}", mode.as_str()));
            }
            UiCommand::ClearChat(id) => {
                let blocked = self
                    .data
                    .contacts
                    .iter()
                    .find(|contact| contact.id() == id)
                    .is_some_and(|contact| {
                        contact.connection_state == ContactConnectionState::Connecting
                    });
                if blocked {
                    return;
                }
                if let Some(messages) = self.data.chats.get_mut(&id) {
                    messages.clear();
                    self.chat.scroll.insert(id, 0);
                }
            }
            UiCommand::OutgoingQueued {
                peer_id,
                message_id,
                sent_at_unix_ms,
                body,
            } => self.append_outgoing_message(peer_id, message_id, sent_at_unix_ms, body),
            UiCommand::OutgoingSettled {
                peer_id,
                message_id,
                delivery,
            } => self.settle_outgoing_message(peer_id, message_id, delivery),
            UiCommand::SendRejected { peer_id, message } => {
                let drafts = self.chat.drafts.get_mut(&peer_id);
                let saved = drafts.is_some_and(|drafts| {
                    drafts.rejected();
                    drafts.has_saved()
                });
                self.status = Some(
                    if saved
                        && self.focus == Panel::Chat
                        && self.chat.mode == ChatMode::Insert
                        && self.active_id().as_ref() == Some(&peer_id)
                    {
                        format!("Ctrl+R Switch drafts | {message}")
                    } else {
                        message
                    },
                );
            }
            UiCommand::IncomingMessage {
                peer_id,
                message_id,
                sent_at_unix_ms,
                body,
            } => self.append_incoming_message(peer_id, message_id, sent_at_unix_ms, body),
            UiCommand::PeerConnectionStateChanged {
                peer_id,
                state,
                selected_path,
                connected_since,
                recovery,
            } => {
                if let Some(contact) = self
                    .data
                    .contacts
                    .iter_mut()
                    .find(|contact| contact.peer_id == peer_id)
                {
                    contact.connection_state = state;
                    contact.recovery = recovery;
                    match state {
                        ContactConnectionState::Connected => {
                            contact.selected_path = selected_path;
                            // Prefer the session-provided timestamp; keep an existing one
                            // if a path-only update omits it so duration stays continuous.
                            contact.connected_since = connected_since.or(contact.connected_since);
                        }
                        ContactConnectionState::Connecting
                        | ContactConnectionState::NotConnected => {
                            contact.selected_path = SelectedPath::unknown();
                            contact.connected_since = None;
                        }
                    }
                }
            }
        }
        if let Some(Overlay::Context(menu)) = &mut self.overlay.overlay {
            for (action, _, enabled) in &mut menu.actions {
                *enabled = Self::menu_action_enabled(&self.data, action);
            }
        }
    }

    fn select_contact(&mut self, peer_id: &PeerId) {
        // A pending contact addition must not move relay actions under the
        // Contacts header and hide their disclosure. Keep text editors intact.
        if self.sidebar.tab == SidebarTab::Relays
            && self.focus != Panel::Chat
            && matches!(self.overlay.overlay, Some(Overlay::Context(_)))
        {
            self.overlay.overlay = None;
        }
        if let Some(index) = self
            .data
            .contacts
            .iter()
            .position(|contact| &contact.peer_id == peer_id)
        {
            self.sidebar.contact_index = index;
        }
        self.sidebar.tab = SidebarTab::Contacts;
        self.details.contacts_scroll = 0;
    }

    fn remove_contact_state(&mut self, peer_id: &PeerId) {
        self.data
            .contacts
            .retain(|contact| &contact.peer_id != peer_id);
        self.data.chats.remove(peer_id);
        self.chat.drafts.remove(peer_id);
        self.chat.scroll.remove(peer_id);
        self.sidebar.contact_index = self.clamped_contact_index();
        self.details.contacts_scroll = 0;
    }

    fn append_outgoing_message(
        &mut self,
        peer_id: PeerId,
        message_id: MessageId,
        sent_at_unix_ms: i64,
        body: String,
    ) {
        if !self.has_contact(&peer_id) {
            return;
        }

        if let Some(drafts) = self.chat.drafts.get_mut(&peer_id) {
            drafts.admitted();
        }
        self.data
            .chats
            .entry(peer_id)
            .or_default()
            .push(MessageView {
                message_id,
                sender: MessageSender::Local,
                timestamp: utc_time_label(sent_at_unix_ms),
                body,
                delivery: Some(DeliveryState::Pending),
            });
    }

    fn settle_outgoing_message(
        &mut self,
        peer_id: PeerId,
        message_id: MessageId,
        delivery: DeliveryState,
    ) {
        let Some(messages) = self.data.chats.get_mut(&peer_id) else {
            return;
        };

        if let Some(message) = messages.iter_mut().find(|message| {
            message.message_id == message_id
                && message.sender == MessageSender::Local
                && message.delivery == Some(DeliveryState::Pending)
        }) {
            message.delivery = Some(delivery);
        }
    }

    fn append_incoming_message(
        &mut self,
        peer_id: PeerId,
        message_id: MessageId,
        sent_at_unix_ms: i64,
        body: String,
    ) {
        if !self.has_contact(&peer_id) {
            return;
        }

        let active = self.active_id().as_ref() == Some(&peer_id);
        self.data
            .chats
            .entry(peer_id.clone())
            .or_default()
            .push(MessageView {
                message_id,
                sender: MessageSender::Contact,
                timestamp: utc_time_label(sent_at_unix_ms),
                body,
                delivery: None,
            });
        if !active
            && let Some(contact) = self
                .data
                .contacts
                .iter_mut()
                .find(|contact| contact.peer_id == peer_id)
        {
            contact.unread_count = contact.unread_count.saturating_add(1);
        }
    }

    fn submit_draft(&mut self) {
        let Some(peer_id) = self.active_id() else {
            return;
        };
        let drafts = self
            .chat
            .drafts
            .get_mut(&peer_id)
            .expect("a visible draft is required for submission");
        if drafts.pending() {
            return;
        }
        match self
            .data
            .contacts
            .iter()
            .find(|contact| contact.peer_id == peer_id)
            .map(|contact| contact.connection_state)
        {
            Some(ContactConnectionState::Connecting) => {
                self.status = Some("Peer connection is being checked".to_owned());
                return;
            }
            Some(ContactConnectionState::NotConnected) => {
                self.status = Some("Peer is not connected".to_owned());
                return;
            }
            Some(ContactConnectionState::Connected) => {}
            None => return,
        }
        self.status = None;
        let body = drafts.submit();
        self.pending_effect = Some(UiEffect::SendText { peer_id, body });
    }

    fn clear_unread_for_selected_contact(&mut self) {
        let index = self.clamped_contact_index();
        if let Some(contact) = self.data.contacts.get_mut(index) {
            contact.unread_count = 0;
        }
    }

    fn has_contact(&self, peer_id: &PeerId) -> bool {
        self.data
            .contacts
            .iter()
            .any(|contact| &contact.peer_id == peer_id)
    }
}

fn log_ui_command_applied(command: &UiCommand) {
    let (event, fields) = match command {
        UiCommand::ContactAdded(contact) => (
            "ui_command_contact_added_applied",
            LogFields::default().peer(&contact.peer_id),
        ),
        UiCommand::ContactAlreadyExists(peer_id) => (
            "ui_command_contact_already_exists_applied",
            LogFields::default().peer(peer_id),
        ),
        UiCommand::ContactRemoved(peer_id) => (
            "ui_command_contact_removed_applied",
            LogFields::default().peer(peer_id),
        ),
        UiCommand::RelaysReplaced(relays) => (
            "ui_command_relays_replaced_applied",
            LogFields::default().detail("relay_count", relays.len().to_string()),
        ),
        UiCommand::TransportModeChanged(mode) => (
            "ui_command_transport_mode_changed_applied",
            LogFields::default().detail("path_mode", mode.as_str()),
        ),
        UiCommand::ClearChat(contact_id) => (
            "ui_command_clear_chat_applied",
            LogFields::default().peer(contact_id),
        ),
        UiCommand::ShowStatus(message) => (
            "ui_command_show_status_applied",
            LogFields::default().detail("message_bytes", message.len().to_string()),
        ),
        UiCommand::SettingsError(_) => ("ui_command_settings_error_applied", LogFields::default()),
        UiCommand::SettingsBlocked(_) => {
            ("ui_command_settings_blocked_applied", LogFields::default())
        }
        UiCommand::OutgoingQueued {
            peer_id,
            message_id,
            sent_at_unix_ms,
            body,
        } => (
            "ui_command_outgoing_queued_applied",
            LogFields::default()
                .peer(peer_id)
                .message(message_id)
                .body_bytes(body.len())
                .sent_at(*sent_at_unix_ms),
        ),
        UiCommand::OutgoingSettled {
            peer_id,
            message_id,
            delivery,
        } => (
            "ui_command_outgoing_settled_applied",
            LogFields::default()
                .peer(peer_id)
                .message(message_id)
                .status(delivery.as_str()),
        ),
        UiCommand::SendRejected { peer_id, message } => (
            "ui_command_send_rejected_applied",
            LogFields::default()
                .peer(peer_id)
                .detail("message_bytes", message.len().to_string()),
        ),
        UiCommand::IncomingMessage {
            peer_id,
            message_id,
            sent_at_unix_ms,
            body,
        } => (
            "ui_command_incoming_message_applied",
            LogFields::default()
                .peer(peer_id)
                .message(message_id)
                .body_bytes(body.len())
                .sent_at(*sent_at_unix_ms),
        ),
        UiCommand::PeerConnectionStateChanged {
            peer_id,
            state,
            selected_path,
            ..
        } => (
            "ui_command_peer_connection_state_changed_applied",
            LogFields::default()
                .peer(peer_id)
                .status(state.as_str())
                .detail("path_kind", selected_path.kind.as_str()),
        ),
    };
    logging::log_event("tui", event, fields);
}

fn move_index(current: usize, delta: i16, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    (current as isize + delta as isize).clamp(0, len.saturating_sub(1) as isize) as usize
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::network::identity::peer_id_from_secret;

    fn peer_id_for_test(byte: u8) -> PeerId {
        peer_id_from_secret(&iroh::SecretKey::from_bytes(&[byte; 32]))
    }

    fn connection_state_changed(peer_id: PeerId, state: ContactConnectionState) -> UiCommand {
        UiCommand::PeerConnectionStateChanged {
            peer_id,
            state,
            selected_path: SelectedPath::unknown(),
            connected_since: None,
            recovery: ContactRecovery::idle(),
        }
    }

    fn app_with_contacts(contacts: Vec<ContactView>) -> TuiApp {
        app_with_own_peer_and_contacts(peer_id_for_test(0), contacts)
    }

    fn app_with_own_peer(own: PeerId) -> TuiApp {
        app_with_own_peer_and_contacts(own, Vec::new())
    }

    fn app_with_own_peer_and_contacts(own: PeerId, contacts: Vec<ContactView>) -> TuiApp {
        let mut app = TuiApp::demo();
        app.data.own_peer_id = own;
        app.data.contacts = contacts;
        app
    }

    #[test]
    fn contacts_menu_exposes_copy_and_add_without_a_selected_contact() {
        let mut app = app_with_contacts(vec![]);
        app.update(Action::OpenContextMenu);

        let Some(Overlay::Context(menu)) = app.overlay_props().overlay else {
            panic!("expected an open context menu");
        };
        assert_eq!(
            menu.actions
                .iter()
                .map(|(_, label, _)| *label)
                .collect::<Vec<_>>(),
            vec!["Copy my ID", "Add contact", "My identity"]
        );
    }

    #[test]
    fn submit_of_valid_other_peer_emits_a_persist_effect() {
        let own = peer_id_for_test(10);
        let other = peer_id_for_test(11);
        let mut app = app_with_own_peer(own);
        app.open_add_contact();
        app.update(Action::Paste(other.as_str().to_owned()));
        app.update(Action::Activate);
        assert_eq!(app.take_effect(), Some(UiEffect::PersistContact(other)));
    }

    #[test]
    fn self_id_and_duplicate_do_not_emit_persistence_effects() {
        let own = peer_id_for_test(12);
        let mut app = app_with_own_peer(own.clone());
        app.open_add_contact();
        app.update(Action::Paste(own.as_str().to_owned()));
        app.update(Action::Activate);
        assert!(app.take_effect().is_none());
        assert_eq!(app.status(), Some("You cannot add your own peer ID"));
    }

    #[test]
    fn duplicate_selects_existing_contact_without_effect() {
        let own = peer_id_for_test(13);
        let other = peer_id_for_test(14);
        let mut app =
            app_with_own_peer_and_contacts(own, vec![ContactView::from_peer_id(other.clone())]);
        app.open_add_contact();
        app.update(Action::Paste(other.as_str().to_owned()));
        app.update(Action::Activate);
        assert!(app.take_effect().is_none());
        assert_eq!(app.status(), Some("Contact already exists"));
        assert_eq!(app.sidebar.contact_index, 0);
    }

    #[test]
    fn invalid_endpoint_id_keeps_draft_and_shows_inline_error() {
        let mut app = app_with_own_peer(peer_id_for_test(15));
        app.open_add_contact();
        app.update(Action::Paste("not-an-id".into()));
        app.update(Action::Activate);
        assert!(app.take_effect().is_none());
        assert!(app.overlay_open());
        match app.overlay.overlay.as_ref() {
            Some(Overlay::AddContact { editor, error, .. }) => {
                assert_eq!(editor.text(), "not-an-id");
                assert_eq!(error.as_deref(), Some("Invalid Iroh EndpointId"));
            }
            other => panic!("expected add-contact overlay, got {other:?}"),
        }
    }

    #[test]
    fn copy_my_id_queues_clipboard_effect() {
        let own = peer_id_for_test(16);
        let mut app = app_with_own_peer(own.clone());
        app.update(Action::OpenContextMenu);
        app.update(Action::Activate);
        assert_eq!(
            app.take_effect(),
            Some(UiEffect::CopyText(own.as_str().to_owned()))
        );
    }

    #[test]
    fn identity_can_be_reopened_and_dismissed_without_copying() {
        let own = peer_id_for_test(20);
        let mut app = app_with_own_peer(own.clone());
        app.show_identity();
        let identity = Overlay::Identity {
            peer_id: own.clone(),
            account_id: app.data.own_account_id,
        };
        assert_eq!(app.overlay_props().overlay, Some(&identity));
        app.update(Action::Activate);
        assert!(!app.overlay_open());
        assert_eq!(
            app.take_effect(),
            Some(UiEffect::CopyText(own.as_str().to_owned()))
        );
        app.update(Action::OpenContextMenu);
        app.update(Action::Navigate(-1));
        app.update(Action::Activate);
        assert_eq!(app.overlay_props().overlay, Some(&identity));
        app.update(Action::CloseOverlay);
        assert!(!app.overlay_open());
        assert_eq!(app.take_effect(), None);
    }

    #[test]
    fn same_account_drafts_and_send_target_follow_the_selected_endpoint() {
        let account = crate::tui::tests::account_id();
        let contacts = [21, 22].map(|index| {
            let mut contact = ContactView::from_peer_id(peer_id_for_test(index));
            contact.account_id = Some(account);
            contact.connection_state = ContactConnectionState::Connected;
            contact
        });
        let second = contacts[1].id();
        let mut app = app_with_contacts(contacts.into());
        enter_draft(&mut app, "first draft");
        app.update(Action::FocusList);
        app.update(Action::Navigate(1));
        assert_eq!(app.details_props().contact.unwrap().id(), second);
        enter_draft(&mut app, "only second");
        app.update(Action::SubmitDraft);
        assert_eq!(
            app.take_effect(),
            Some(UiEffect::SendText {
                peer_id: second.clone(),
                body: "only second".into()
            })
        );
        app.apply_command(UiCommand::ContactRemoved(second));
        assert_eq!(app.chat_props().draft, "first draft");
        assert_eq!(
            app.details_props().contact.unwrap().account_id,
            Some(account)
        );
    }

    #[test]
    fn submit_emits_send_effect_but_keeps_draft_until_queue_admission() {
        let mut contact = ContactView::from_peer_id(peer_id_for_test(1));
        contact.connection_state = ContactConnectionState::Connected;
        let mut app = app_with_contacts(vec![contact]);
        enter_draft(&mut app, "hello");
        app.update(Action::SubmitDraft);
        assert_eq!(
            app.take_effect(),
            Some(UiEffect::SendText {
                peer_id: peer_id_for_test(1),
                body: "hello".into(),
            })
        );
        assert_eq!(app.chat_props().draft, "hello");
        for action in [
            Action::MoveCursor(-1),
            Action::Backspace,
            Action::Delete,
            Action::ExitInsert,
            Action::EnterInsert,
            Action::SwitchDraft,
            Action::SubmitDraft,
        ] {
            app.update(action);
            assert_eq!(app.chat_props().draft, "hello");
            assert_eq!(app.chat_props().cursor, 5);
            assert_eq!(app.take_effect(), None);
        }
    }

    #[test]
    fn late_admission_keeps_only_the_next_draft_with_its_cursor() {
        let peer = peer_id_for_test(32);
        let mut contact = ContactView::from_peer_id(peer.clone());
        contact.connection_state = ContactConnectionState::Connected;
        let mut app = app_with_contacts(vec![contact]);
        enter_draft(&mut app, "one");
        app.update(Action::SubmitDraft);
        assert!(matches!(app.take_effect(), Some(UiEffect::SendText { .. })));
        app.update(Action::Paste("one👋".into()));
        app.update(Action::MoveCursor(-1));
        app.apply_command(UiCommand::OutgoingQueued {
            peer_id: peer,
            message_id: MessageId::new([32; 16]),
            sent_at_unix_ms: 0,
            body: "one".into(),
        });
        assert_eq!(app.chat_props().draft, "one👋");
        assert_eq!(app.chat_props().cursor, 3);
        app.update(Action::SubmitDraft);
        assert!(
            matches!(app.take_effect(), Some(UiEffect::SendText {body, ..}) if body == "one👋")
        );
    }

    #[test]
    fn repeated_rejection_keeps_both_drafts_separate_until_manual_admission() {
        let peer = peer_id_for_test(33);
        let mut contact = ContactView::from_peer_id(peer.clone());
        contact.connection_state = ContactConnectionState::Connected;
        let mut app = app_with_contacts(vec![contact]);
        enter_draft(&mut app, "👋");
        app.update(Action::SubmitDraft);
        assert!(matches!(app.take_effect(), Some(UiEffect::SendText { .. })));
        app.update(Action::Paste("abc".into()));
        app.update(Action::MoveCursor(-1));
        app.update(Action::SubmitDraft);
        let rejection = UiCommand::SendRejected {
            peer_id: peer.clone(),
            message: "Message queue is full".into(),
        };
        app.apply_command(rejection.clone());
        assert_eq!(app.take_effect(), None);
        assert!(app.footer_props().status.unwrap().contains("Ctrl+R"));
        for _ in 0..3 {
            assert_eq!(app.chat_props().draft, "abc");
            assert_eq!(app.chat_props().cursor, 2);
            app.update(Action::SwitchDraft);
            assert_eq!(app.chat_props().draft, "👋");
            assert_eq!(app.chat_props().cursor, 1);
            app.update(Action::SubmitDraft);
            assert!(
                matches!(app.take_effect(), Some(UiEffect::SendText {body, ..}) if body == "👋")
            );
            app.apply_command(rejection.clone());
        }
        app.update(Action::SubmitDraft);
        assert!(matches!(app.take_effect(), Some(UiEffect::SendText {body, ..}) if body == "abc"));
        app.apply_command(UiCommand::OutgoingQueued {
            peer_id: peer,
            message_id: MessageId::new([33; 16]),
            sent_at_unix_ms: 0,
            body: "abc".into(),
        });
        assert_eq!(app.chat_props().draft, "👋");
        app.update(Action::SwitchDraft);
        assert_eq!(app.chat_props().draft, "👋");
        assert_eq!(app.take_effect(), None);
    }

    #[test]
    fn submit_while_not_connected_keeps_draft_and_skips_effect() {
        let mut app = app_with_contacts(vec![ContactView::from_peer_id(peer_id_for_test(1))]);
        enter_draft(&mut app, "hello");
        app.update(Action::SubmitDraft);
        assert_eq!(app.take_effect(), None);
        assert_eq!(app.chat_props().draft, "hello");
        assert_eq!(app.status(), Some("Peer is not connected"));
    }

    #[test]
    fn contact_added_and_duplicate_use_the_same_selection_rule() {
        let peer = peer_id_for_test(30);
        let mut app = app_with_own_peer(peer_id_for_test(31));
        app.sidebar.tab = SidebarTab::Relays;
        app.details.contacts_scroll = 7;

        app.apply_command(UiCommand::ContactAdded(ContactView::from_peer_id(
            peer.clone(),
        )));
        app.apply_command(UiCommand::ContactAlreadyExists(peer));

        assert_eq!(app.sidebar.contact_index, 0);
        assert_eq!(app.sidebar.tab, SidebarTab::Contacts);
        assert_eq!(app.details.contacts_scroll, 0);
    }

    #[test]
    fn settlement_only_updates_an_existing_local_message() {
        let peer = peer_id_for_test(33);
        let message_id = MessageId::new([33; 16]);
        let mut app = app_with_contacts(vec![ContactView::from_peer_id(peer.clone())]);

        app.apply_command(UiCommand::OutgoingQueued {
            peer_id: peer.clone(),
            message_id,
            sent_at_unix_ms: 0,
            body: "hello".into(),
        });

        app.apply_command(UiCommand::OutgoingSettled {
            peer_id: peer.clone(),
            message_id,
            delivery: DeliveryState::Delivered,
        });

        assert_eq!(
            app.data.chats[&peer][0].delivery,
            Some(DeliveryState::Delivered)
        );

        let missing = peer_id_for_test(34);
        app.apply_command(UiCommand::OutgoingSettled {
            peer_id: missing.clone(),
            message_id,
            delivery: DeliveryState::Failed,
        });
        assert!(!app.data.chats.contains_key(&missing));
    }

    #[test]
    fn incoming_for_inactive_contact_increments_unread_until_that_contact_is_selected() {
        let first = ContactView::from_peer_id(peer_id_for_test(1));
        let second = ContactView::from_peer_id(peer_id_for_test(2));
        let mut app = app_with_contacts(vec![first, second]);
        app.apply_command(incoming(peer_id_for_test(2), "hello"));
        assert_eq!(app.data.contacts[1].unread_count, 1);
        app.update(Action::Navigate(1));
        assert_eq!(app.data.contacts[1].unread_count, 0);
    }

    #[test]
    fn send_rejected_preserves_draft_and_clears_pending_admission() {
        let peer = peer_id_for_test(1);
        let mut contact = ContactView::from_peer_id(peer.clone());
        contact.connection_state = ContactConnectionState::Connected;
        let mut app = app_with_contacts(vec![contact]);
        enter_draft(&mut app, "hello");
        app.update(Action::SubmitDraft);
        assert!(matches!(app.take_effect(), Some(UiEffect::SendText { .. })));
        app.apply_command(UiCommand::SendRejected {
            peer_id: peer.clone(),
            message: "Message queue is full".into(),
        });
        assert_eq!(app.chat_props().draft, "hello");
        assert!(!app.chat.drafts[&peer].pending());
        assert_eq!(app.status(), Some("Message queue is full"));
        app.update(Action::SubmitDraft);
        assert!(matches!(app.take_effect(), Some(UiEffect::SendText { .. })));
        assert_eq!(app.status(), None);
    }

    #[test]
    fn recovery_never_resubmits_or_confirms_an_unconfirmed_message() {
        let peer = peer_id_for_test(35);
        let message_id = MessageId::new([35; 16]);
        let mut contact = ContactView::from_peer_id(peer.clone());
        contact.connection_state = ContactConnectionState::Connected;
        let mut app = app_with_contacts(vec![contact]);
        enter_draft(&mut app, "hello");
        app.update(Action::SubmitDraft);
        assert!(matches!(app.take_effect(), Some(UiEffect::SendText { .. })));
        app.apply_command(UiCommand::OutgoingQueued {
            peer_id: peer.clone(),
            message_id,
            sent_at_unix_ms: 0,
            body: "hello".into(),
        });
        app.apply_command(UiCommand::OutgoingSettled {
            peer_id: peer.clone(),
            message_id,
            delivery: DeliveryState::Unconfirmed,
        });
        for state in [
            ContactConnectionState::Connecting,
            ContactConnectionState::Connected,
        ] {
            app.apply_command(connection_state_changed(peer.clone(), state));
        }
        app.update(Action::SubmitDraft);
        assert_eq!(app.take_effect(), None);
        app.apply_command(UiCommand::OutgoingSettled {
            peer_id: peer.clone(),
            message_id,
            delivery: DeliveryState::Delivered,
        });
        assert_eq!(
            app.data.chats[&peer][0].delivery,
            Some(DeliveryState::Unconfirmed)
        );
    }

    #[test]
    fn stale_outgoing_settled_does_not_create_a_message() {
        let mut app = app_with_contacts(vec![ContactView::from_peer_id(peer_id_for_test(1))]);
        app.apply_command(UiCommand::OutgoingSettled {
            peer_id: peer_id_for_test(1),
            message_id: MessageId::new([9; 16]),
            delivery: DeliveryState::Delivered,
        });
        assert!(!app.data.chats.contains_key(&peer_id_for_test(1)));
    }

    #[test]
    fn removed_contact_clears_chat_editor_scroll_and_pending_send_state() {
        let peer = peer_id_for_test(32);
        let mut app = app_with_contacts(vec![ContactView::from_peer_id(peer.clone())]);
        enter_draft(&mut app, "pending");
        app.chat.drafts.get_mut(&peer).unwrap().submit();
        app.chat.scroll.insert(peer.clone(), 3);
        app.data.chats.insert(peer.clone(), Vec::new());

        app.apply_command(UiCommand::ContactRemoved(peer.clone()));

        assert!(
            !app.data
                .contacts
                .iter()
                .any(|contact| contact.peer_id == peer)
        );
        assert!(!app.data.chats.contains_key(&peer));
        assert!(!app.chat.drafts.contains_key(&peer));
        assert!(!app.chat.scroll.contains_key(&peer));
    }

    #[test]
    fn incoming_message_for_a_missing_contact_is_ignored() {
        let missing = peer_id_for_test(35);
        let mut app = app_with_contacts(Vec::new());

        app.apply_command(incoming(missing.clone(), "late hello"));

        assert!(!app.data.chats.contains_key(&missing));
        assert!(
            !app.data
                .contacts
                .iter()
                .any(|contact| contact.peer_id == missing)
        );
    }

    #[test]
    fn clear_chat_for_missing_contact_does_not_recreate_history() {
        let missing = peer_id_for_test(36);
        let mut app = app_with_contacts(Vec::new());

        app.apply_command(UiCommand::ClearChat(missing.clone()));

        assert!(!app.data.chats.contains_key(&missing));
        assert!(!app.chat.scroll.contains_key(&missing));
    }

    #[test]
    fn clear_chat_while_connecting_keeps_history() {
        let peer = peer_id_for_test(37);
        let mut contact = ContactView::from_peer_id(peer.clone());
        contact.connection_state = ContactConnectionState::Connecting;
        let mut app = app_with_contacts(vec![contact]);
        seed_chat(&mut app, &peer, "keep me");

        app.apply_command(UiCommand::ClearChat(peer.clone()));

        assert_eq!(app.data.chats[&peer].len(), 1);
        assert_eq!(app.data.chats[&peer][0].body, "keep me");
    }

    #[test]
    fn open_clear_chat_menu_blocks_after_connected_becomes_connecting() {
        let peer = peer_id_for_test(38);
        let mut contact = ContactView::from_peer_id(peer.clone());
        contact.connection_state = ContactConnectionState::Connected;
        let mut app = app_with_contacts(vec![contact]);
        seed_chat(&mut app, &peer, "keep me");
        app.focus = Panel::Chat;

        app.update(Action::OpenContextMenu);
        app.apply_command(connection_state_changed(
            peer.clone(),
            ContactConnectionState::Connecting,
        ));
        app.update(Action::Activate);

        assert!(matches!(app.overlay.overlay, Some(Overlay::Context(_))));
        assert_eq!(app.data.chats[&peer].len(), 1);
    }

    /// A disconnected contact must expose a working explicit reconnect action.
    #[test]
    fn disconnected_contact_menu_requests_an_immediate_reconnect() {
        let peer = peer_id_for_test(60);
        let mut contact = ContactView::from_peer_id(peer.clone());
        contact.connection_state = ContactConnectionState::NotConnected;
        let mut app = app_with_contacts(vec![contact]);

        app.update(Action::OpenContextMenu);
        app.update(Action::Navigate(2));
        app.update(Action::Activate);

        assert!(app.overlay.overlay.is_none());
        assert_eq!(app.take_effect(), Some(UiEffect::RetryContact(peer)));
    }

    #[test]
    fn connecting_grant_can_be_withdrawn_without_waiting_for_a_handshake() {
        let peer = peer_id_for_test(76);
        let mut contact = ContactView::from_peer_id(peer.clone());
        contact.account_id = Some(crate::tui::tests::account_id());
        contact.connection_state = ContactConnectionState::Connecting;
        let mut app = app_with_contacts(vec![contact]);
        app.update(Action::OpenContextMenu);
        app.update(Action::Navigate(3));
        app.update(Action::Activate);
        app.update(Action::Navigate(1));
        app.update(Action::Activate);
        assert_eq!(app.take_effect(), Some(UiEffect::RemoveContact(peer)));
    }

    #[test]
    fn connected_contact_can_request_recovery_unless_a_dial_is_in_progress() {
        let peer = peer_id_for_test(61);
        let mut contact = ContactView::from_peer_id(peer.clone());
        contact.connection_state = ContactConnectionState::Connected;
        let mut app = app_with_contacts(vec![contact]);

        app.update(Action::OpenContextMenu);
        let Some(Overlay::Context(menu)) = app.overlay.overlay.as_ref() else {
            panic!("expected a context menu");
        };
        let (action, label, enabled) = menu
            .actions
            .iter()
            .find(|(action, _, _)| matches!(action, MenuAction::Reconnect(_)))
            .expect("reconnect entry");
        assert_eq!(*label, "Reconnect");
        assert!(enabled, "the current path may no longer carry messages");
        assert_eq!(action, &MenuAction::Reconnect(peer.clone()));

        app.update(Action::Navigate(2));
        app.update(Action::Activate);
        assert_eq!(
            app.take_effect(),
            Some(UiEffect::RetryContact(peer.clone()))
        );
        app.update(Action::OpenContextMenu);
        app.update(Action::Navigate(2));
        app.apply_command(connection_state_changed(
            peer,
            ContactConnectionState::Connecting,
        ));
        let Some(Overlay::Context(menu)) = app.overlay.overlay.as_ref() else {
            panic!("expected an open context menu");
        };
        assert!(!menu.actions[menu.selected].2);
        app.update(Action::Activate);
        assert!(app.take_effect().is_none());
    }

    /// Connection updates must replace the stored recovery diagnostics.
    #[test]
    fn connection_updates_store_recovery_diagnostics() {
        let peer = peer_id_for_test(62);
        let mut app = app_with_contacts(vec![ContactView::from_peer_id(peer.clone())]);
        let next_dial_at = Instant::now() + Duration::from_secs(4);

        app.apply_command(UiCommand::PeerConnectionStateChanged {
            peer_id: peer.clone(),
            state: ContactConnectionState::NotConnected,
            selected_path: SelectedPath::unknown(),
            connected_since: None,
            recovery: ContactRecovery {
                dial_failures: 2,
                next_dial_at: Some(next_dial_at),
                last_dial_error: Some("dial failed".to_owned()),
            },
        });
        assert_eq!(app.data.contacts[0].recovery.dial_failures, 2);
        assert!(app.data.contacts[0].recovery.is_retrying());
        assert_eq!(
            app.data.contacts[0].recovery.next_dial_at,
            Some(next_dial_at)
        );

        // A later successful connection publishes clean diagnostics.
        app.apply_command(UiCommand::PeerConnectionStateChanged {
            peer_id: peer,
            state: ContactConnectionState::Connected,
            selected_path: SelectedPath::unknown(),
            connected_since: Some(Instant::now()),
            recovery: ContactRecovery::idle(),
        });
        assert_eq!(app.data.contacts[0].recovery, ContactRecovery::idle());
    }

    /// The relay menu must expose every transport mode and mark the active one.
    #[test]
    fn relay_menu_exposes_transport_modes_with_the_current_one_disabled() {
        let mut app = app_with_own_peer(peer_id_for_test(63));
        app.data.relays = vec![RelayView {
            id: 0,
            url: "https://relay.example.test.".to_owned(),
            source: RelaySource::BuiltIn,
            enabled: true,
        }];
        app.data.transport_mode = TransportMode::Saved(IrohPathMode::RelayOnly);
        app.update(Action::SelectSidebarTab(SidebarTab::Relays));
        app.update(Action::OpenContextMenu);

        let Some(Overlay::Context(menu)) = app.overlay.overlay.as_ref() else {
            panic!("expected a relay context menu");
        };
        let modes: Vec<(IrohPathMode, bool)> = menu
            .actions
            .iter()
            .filter_map(|(action, _, enabled)| match action {
                MenuAction::SetTransportMode(mode) => Some((*mode, *enabled)),
                _ => None,
            })
            .collect();
        assert_eq!(
            modes,
            vec![
                (IrohPathMode::Auto, true),
                (IrohPathMode::RelayOnly, false),
                (IrohPathMode::DirectOnly, true),
            ]
        );
    }

    /// Selecting a transport mode must request it from the application layer.
    #[test]
    fn selecting_a_transport_mode_emits_the_requested_mode() {
        let mut app = app_with_own_peer(peer_id_for_test(64));
        app.update(Action::SelectSidebarTab(SidebarTab::Relays));
        app.update(Action::OpenContextMenu);
        app.update(Action::Navigate(2));
        app.update(Action::Activate);

        assert!(app.overlay.overlay.is_none());
        assert_eq!(
            app.take_effect(),
            Some(UiEffect::SetTransportMode(IrohPathMode::DirectOnly))
        );
    }

    #[test]
    fn failed_mode_edit_preserves_the_active_mode_and_override() {
        let mut app = TuiApp::demo();
        let original = TransportMode::Temporary {
            active: IrohPathMode::Auto,
            saved: IrohPathMode::RelayOnly,
        };
        app.data.transport_mode = original;
        app.update(Action::SelectSidebarTab(SidebarTab::Relays));
        app.update(Action::OpenContextMenu);
        app.update(Action::Navigate(2));
        app.update(Action::Activate);
        assert_eq!(
            app.take_effect(),
            Some(UiEffect::SetTransportMode(IrohPathMode::DirectOnly))
        );
        app.apply_command(UiCommand::SettingsError("Bind failed".into()));
        assert_eq!(app.data.transport_mode, original);
        assert_eq!(app.settings_error().unwrap().message, "Bind failed");
        app.update(Action::CloseOverlay);
        assert!(!app.overlay_open());
        app.apply_command(UiCommand::TransportModeChanged(IrohPathMode::DirectOnly));
        assert_eq!(
            app.data.transport_mode,
            TransportMode::Temporary {
                active: IrohPathMode::DirectOnly,
                saved: IrohPathMode::RelayOnly
            }
        );
        assert_eq!(app.status(), Some("Session only: direct-only"));
    }

    /// The relay menu must address relays by URL and only allow removing user ones.
    #[test]
    fn relay_menu_offers_toggle_and_user_only_removal() {
        let mut app = app_with_own_peer(peer_id_for_test(65));
        app.data.relays = vec![
            RelayView {
                id: 0,
                url: "https://built-in.example.test.".to_owned(),
                source: RelaySource::BuiltIn,
                enabled: true,
            },
            RelayView {
                id: 1,
                url: "https://user.example.test.".to_owned(),
                source: RelaySource::User,
                enabled: false,
            },
        ];
        app.update(Action::SelectSidebarTab(SidebarTab::Relays));
        app.sidebar.relay_index = 0;
        app.update(Action::OpenContextMenu);

        let Some(Overlay::Context(menu)) = app.overlay.overlay.as_ref() else {
            panic!("expected a relay context menu");
        };
        let toggle = menu
            .actions
            .iter()
            .find(|(action, _, _)| matches!(action, MenuAction::ToggleRelay(_)))
            .expect("toggle entry");
        assert_eq!(
            toggle.0,
            MenuAction::ToggleRelay("https://built-in.example.test.".to_owned())
        );
        assert!(toggle.2);
        let remove = menu
            .actions
            .iter()
            .find(|(action, _, _)| matches!(action, MenuAction::RemoveRelay(_)))
            .expect("remove entry");
        assert!(!remove.2, "a built-in relay must not be removable");
    }

    /// Toggling a relay must request the opposite of its current state.
    #[test]
    fn toggling_a_disabled_relay_requests_enabling_it() {
        let mut app = app_with_own_peer(peer_id_for_test(66));
        app.data.relays = vec![RelayView {
            id: 0,
            url: "https://relay.example.test.".to_owned(),
            source: RelaySource::User,
            enabled: false,
        }];
        app.update(Action::SelectSidebarTab(SidebarTab::Relays));
        app.update(Action::OpenContextMenu);
        // Transport modes occupy the first three entries, then Add relay.
        app.update(Action::Navigate(4));
        app.update(Action::Activate);

        assert_eq!(
            app.take_effect(),
            Some(UiEffect::SetRelayEnabled {
                url: "https://relay.example.test.".to_owned(),
                enabled: true,
            })
        );
    }

    /// The add-relay modal must reject unusable input inline.
    #[test]
    fn add_relay_modal_rejects_invalid_urls_inline() {
        let mut app = app_with_own_peer(peer_id_for_test(67));
        app.update(Action::SelectSidebarTab(SidebarTab::Relays));
        app.update(Action::OpenContextMenu);
        app.update(Action::Navigate(3));
        app.update(Action::Activate);
        assert!(matches!(
            app.overlay.overlay,
            Some(Overlay::AddRelay { .. })
        ));

        app.update(Action::Activate);
        assert!(app.take_effect().is_none(), "empty input must not be sent");
        assert!(matches!(
            app.overlay.overlay,
            Some(Overlay::AddRelay { ref error, .. }) if error.is_some()
        ));

        for ch in "not a relay".chars() {
            app.update(Action::InsertChar(ch));
        }
        app.update(Action::Activate);
        assert!(
            app.take_effect().is_none(),
            "invalid input must not reach the application layer"
        );
        assert!(matches!(
            app.overlay.overlay,
            Some(Overlay::AddRelay { ref error, .. }) if error.is_some()
        ));
    }

    /// A valid relay URL must be forwarded for persistence.
    #[test]
    fn add_relay_modal_forwards_a_valid_url() {
        let mut app = app_with_own_peer(peer_id_for_test(68));
        app.update(Action::SelectSidebarTab(SidebarTab::Relays));
        app.update(Action::OpenContextMenu);
        app.update(Action::Navigate(3));
        app.update(Action::Activate);

        for ch in "https://relay.example.test.".chars() {
            app.update(Action::InsertChar(ch));
        }
        app.update(Action::Activate);

        assert!(app.overlay.overlay.is_none());
        assert_eq!(
            app.take_effect(),
            Some(UiEffect::AddRelay {
                url: "https://relay.example.test.".to_owned(),
            })
        );
    }

    /// Relay rows replaced by the application layer must be shown verbatim.
    ///
    /// Replacing a longer list must also pull the selection back into range, which
    /// is what keeps the details panel pointing at a row that still exists.
    #[test]
    fn relays_replaced_command_updates_the_displayed_rows() {
        let mut app = app_with_own_peer(peer_id_for_test(69));
        app.sidebar.tab = SidebarTab::Relays;
        app.sidebar.relay_index = 1;

        app.apply_command(UiCommand::RelaysReplaced(vec![
            RelayView {
                id: 0,
                url: "https://first.example.test.".to_owned(),
                source: RelaySource::User,
                enabled: true,
            },
            RelayView {
                id: 1,
                url: "https://second.example.test.".to_owned(),
                source: RelaySource::User,
                enabled: false,
            },
        ]));
        assert_eq!(app.data.relays.len(), 2);
        assert!(!app.data.relays[1].enabled);
        assert_eq!(app.sidebar_props().selected, 1);

        app.update(Action::OpenContextMenu);
        app.update(Action::Navigate(4));
        app.apply_command(UiCommand::ContactAdded(ContactView::from_peer_id(
            peer_id_for_test(70),
        )));
        let mut relays = app.data.relays.clone();
        relays[1].enabled = true;
        app.apply_command(UiCommand::RelaysReplaced(relays));
        assert!(!app.overlay_open());
        app.update(Action::Activate);
        assert_eq!(app.take_effect(), None);
        app.update(Action::SelectSidebarTab(SidebarTab::Relays));

        // The shorter list can no longer address index 1.
        app.apply_command(UiCommand::RelaysReplaced(vec![RelayView {
            id: 0,
            url: "https://first.example.test.".to_owned(),
            source: RelaySource::User,
            enabled: true,
        }]));
        assert_eq!(app.data.relays.len(), 1);
        assert_eq!(app.sidebar_props().selected, 0);

        app.apply_command(UiCommand::TransportModeChanged(IrohPathMode::DirectOnly));
        assert_eq!(
            app.data.transport_mode,
            TransportMode::Saved(IrohPathMode::DirectOnly)
        );
    }

    #[test]
    fn open_clear_chat_menu_allows_action_after_connecting_becomes_connected() {
        let peer = peer_id_for_test(39);
        let mut contact = ContactView::from_peer_id(peer.clone());
        contact.connection_state = ContactConnectionState::Connecting;
        let mut app = app_with_contacts(vec![contact]);
        seed_chat(&mut app, &peer, "clear me");
        app.focus = Panel::Chat;

        app.update(Action::OpenContextMenu);
        app.apply_command(connection_state_changed(
            peer.clone(),
            ContactConnectionState::Connected,
        ));
        app.update(Action::Activate);
        assert!(matches!(
            app.overlay.overlay,
            Some(Overlay::Confirm {
                action: MenuAction::ClearChat(_),
                ..
            })
        ));
        app.update(Action::Navigate(1));
        app.update(Action::Activate);

        assert!(app.data.chats[&peer].is_empty());
        assert!(!app.overlay_open());
    }

    #[test]
    fn peer_connection_state_updates_existing_contact_and_ignores_unknown_peers() {
        let peer = peer_id_for_test(1);
        let unknown = peer_id_for_test(2);
        let mut app = app_with_contacts(vec![ContactView::from_peer_id(peer.clone())]);
        assert_eq!(
            app.data.contacts[0].connection_state,
            ContactConnectionState::NotConnected
        );

        app.apply_command(connection_state_changed(
            peer.clone(),
            ContactConnectionState::Connecting,
        ));
        assert_eq!(
            app.data.contacts[0].connection_state,
            ContactConnectionState::Connecting
        );

        app.apply_command(connection_state_changed(
            peer.clone(),
            ContactConnectionState::Connected,
        ));
        assert_eq!(
            app.data.contacts[0].connection_state,
            ContactConnectionState::Connected
        );

        app.apply_command(connection_state_changed(
            unknown,
            ContactConnectionState::Connected,
        ));
        assert_eq!(app.data.contacts.len(), 1);
        assert_eq!(app.data.contacts[0].peer_id, peer);
    }

    #[test]
    fn enriched_connection_updates_apply_path_and_retain_duration_across_path_migration() {
        let peer = peer_id_for_test(41);
        let mut app = app_with_contacts(vec![ContactView::from_peer_id(peer.clone())]);
        let since = Instant::now();

        app.apply_command(UiCommand::PeerConnectionStateChanged {
            peer_id: peer.clone(),
            state: ContactConnectionState::Connected,
            selected_path: SelectedPath::new(
                crate::domain::connection::SelectedPathKind::Relay,
                Some("relay:https://relay.example.test.".into()),
            ),
            connected_since: Some(since),
            recovery: ContactRecovery::idle(),
        });
        assert_eq!(
            app.data.contacts[0].selected_path.kind,
            crate::domain::connection::SelectedPathKind::Relay
        );
        assert_eq!(app.data.contacts[0].connected_since, Some(since));

        app.apply_command(UiCommand::PeerConnectionStateChanged {
            peer_id: peer.clone(),
            state: ContactConnectionState::Connected,
            selected_path: SelectedPath::new(
                crate::domain::connection::SelectedPathKind::DirectIp,
                Some("ip:192.0.2.10:44321".into()),
            ),
            connected_since: Some(since),
            recovery: ContactRecovery::idle(),
        });
        assert_eq!(
            app.data.contacts[0].selected_path.kind,
            crate::domain::connection::SelectedPathKind::DirectIp
        );
        assert_eq!(
            app.data.contacts[0].selected_path.remote_address.as_deref(),
            Some("ip:192.0.2.10:44321")
        );
        assert_eq!(app.data.contacts[0].connected_since, Some(since));

        let props = app.details_props();
        assert!(props.connected_for.is_some());

        app.apply_command(connection_state_changed(
            peer,
            ContactConnectionState::NotConnected,
        ));
        assert_eq!(app.data.contacts[0].selected_path, SelectedPath::unknown());
        assert!(app.data.contacts[0].connected_since.is_none());
        assert!(app.details_props().connected_for.is_none());
    }

    #[test]
    fn connecting_animation_advances_only_while_a_contact_is_connecting() {
        let peer = peer_id_for_test(1);
        let mut contact = ContactView::from_peer_id(peer);
        contact.connection_state = ContactConnectionState::Connecting;
        let mut app = app_with_contacts(vec![contact]);

        assert_eq!(app.sidebar_props().connecting_frame, 0);
        app.advance_connecting_animation();
        assert_eq!(app.sidebar_props().connecting_frame, 1);

        for _ in 0..CONNECTING_FRAME_COUNT - 1 {
            app.advance_connecting_animation();
        }
        assert_eq!(app.sidebar_props().connecting_frame, 0);

        app.data.contacts[0].connection_state = ContactConnectionState::Connected;
        app.advance_connecting_animation();
        assert_eq!(app.sidebar_props().connecting_frame, 0);
    }

    #[test]
    fn first_run_allows_quit_before_acknowledgement() {
        let mut app = app_with_own_peer(peer_id_for_test(22));
        app.show_identity();
        app.update(Action::Quit);
        assert!(matches!(
            app.overlay_props().overlay,
            Some(Overlay::Identity { .. })
        ));
        assert!(app.should_quit);
    }

    /// Every added contact must appear in the list the sidebar renders.
    #[test]
    fn applying_contact_added_updates_visible_list() {
        let mut app = app_with_own_peer(peer_id_for_test(17));
        let first = ContactView::from_peer_id(peer_id_for_test(18));
        let second = ContactView::from_peer_id(peer_id_for_test(19));

        app.apply_command(UiCommand::ContactAdded(first.clone()));
        app.apply_command(UiCommand::ContactAdded(second.clone()));

        let props = app.sidebar_props();
        assert_eq!(props.contacts.len(), 2);
        assert!(
            props
                .contacts
                .iter()
                .any(|contact| contact.peer_id == first.peer_id)
        );
        assert!(
            props
                .contacts
                .iter()
                .any(|contact| contact.peer_id == second.peer_id)
        );
    }

    fn enter_draft(app: &mut TuiApp, body: &str) {
        app.focus = Panel::Chat;
        app.update(Action::EnterInsert);
        for ch in body.chars() {
            app.update(Action::InsertChar(ch));
        }
    }

    fn seed_chat(app: &mut TuiApp, peer: &PeerId, body: &str) {
        app.data.chats.insert(
            peer.clone(),
            vec![MessageView {
                message_id: MessageId::new([7; 16]),
                sender: MessageSender::Local,
                timestamp: "00:00 UTC".into(),
                body: body.into(),
                delivery: Some(DeliveryState::Delivered),
            }],
        );
    }

    fn incoming(peer_id: PeerId, body: &str) -> UiCommand {
        UiCommand::IncomingMessage {
            peer_id,
            message_id: MessageId::new([3; 16]),
            sent_at_unix_ms: 0,
            body: body.into(),
        }
    }
}
