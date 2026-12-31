//! Central TUI state machine and the typed command/effect boundary.
//!
//! [`TuiApp`] owns the shared `TuiData`, focus, overlay state, drafts, scroll
//! offsets, and the selected UI configuration. It is the only component that
//! applies [`UiCommand`] values to shared data; renderers receive immutable
//! props and leave work to the application layer as [`UiEffect`] values.

use std::time::Instant;

#[cfg(test)]
mod form_tests;
mod friend;
mod profile;

use crate::domain::{
    account_profile::{ProfileIntent, ProfileUpdate},
    connection::ContactConnectionState,
    contact::{ContactId, Grant},
    friend::{FriendIntent, FriendUpdate},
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
    contact_log,
    model::{
        ContactView, DeliveryState, MessageSender, MessageView, RelayView, TransportMode, TuiData,
        utc_time_label,
    },
};

/// Work the TUI asks the application or session layer to perform.
///
/// Effects are produced by state transitions and dispatched once by the outer
/// event loop, so rendering itself stays free of side effects.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum UiEffect {
    Profile(ProfileIntent),
    Friend(FriendIntent),
    /// Persists a validated new contact before it appears in the list.
    PersistContact(PeerId),
    /// Removes a contact from storage and the live allowlist.
    RemoveContact(ContactId),
    RemoveDevice(Grant),
    RetryContact(Grant),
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
        contact_id: ContactId,
        body: String,
    },
}

/// Update from the application or session layer that the TUI applies centrally.
///
/// Commands are the only path by which shared `TuiData` changes, so the TUI
/// cannot observe a partially applied session update.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum UiCommand {
    Profile(ProfileUpdate),
    Friend(FriendUpdate),
    /// Reconcile visible rows without transferring conversation ownership.
    ContactsReplaced(Vec<ContactView>),
    ContactAdded(ContactId),
    ContactAlreadyExists(ContactId),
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
        contact_id: ContactId,
        message_id: MessageId,
        sent_at_unix_ms: i64,
        body: String,
    },
    OutgoingSettled {
        contact_id: ContactId,
        message_id: MessageId,
        delivery: DeliveryState,
    },
    SendRejected {
        contact_id: ContactId,
        message: String,
    },
    IncomingMessage {
        contact_id: ContactId,
        message_id: MessageId,
        sent_at_unix_ms: i64,
        body: String,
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
                profile: crate::tui::tests::profile(),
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
            account_id: self.data.profile.account,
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
            form_open: (self.overlay.profile.is_some() || self.friend_props().is_some())
                && self.overlay.settings_error.is_none(),
            overlay_text_entry: self.overlay.settings_error.is_none()
                && (self
                    .overlay
                    .profile
                    .as_ref()
                    .is_some_and(|state| state.editing())
                    || self
                        .friend_props()
                        .is_some_and(|props| props.state.editing())
                    || matches!(
                        self.overlay.overlay,
                        Some(Overlay::AddContact { .. }) | Some(Overlay::AddRelay { .. })
                    )),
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
        let device_index = contact.map_or(0, |row| self.device_index(row));
        let connected_for = contact.and_then(|contact| {
            contact
                .devices
                .get(device_index)?
                .connected_since
                .map(|since| Instant::now().saturating_duration_since(since))
        });
        DetailsProps {
            focused: self.focus == Panel::Details,
            tab: self.sidebar.tab,
            contact,
            device_index,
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
            let drafts = self.chat.drafts.get(&self.active_id()?)?;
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
            status: self.status.as_deref().or_else(draft_hint).or_else(|| {
                self.overlay
                    .friend
                    .as_ref()
                    .filter(|state| state.hidden && self.chat.mode != ChatMode::Insert)
                    .map(|state| state.background_hint())
            }),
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
        self.overlay.profile.is_some()
            || self.friend_props().is_some()
            || self.overlay.overlay.is_some()
            || self.overlay.settings_error.is_some()
    }

    pub(crate) fn settings_error(&self) -> Option<&SettingsError> {
        self.overlay.settings_error.as_ref()
    }

    pub fn update(&mut self, action: Action) {
        if !matches!(action, Action::Noop | Action::SubmitDraft) {
            self.status = None;
        }
        if action == Action::Quit {
            // Shutdown can win the session's select before it receives Stop.
            // Require a fresh quit after the user can see the outcome.
            if self
                .overlay
                .profile
                .as_ref()
                .is_some_and(|state| state.stopping())
                || self
                    .overlay
                    .friend
                    .as_ref()
                    .is_some_and(|state| state.committing())
            {
                return;
            }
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
        if self.friend_props().is_some() {
            self.update_friend(action);
            return;
        }
        if self.overlay.profile.is_some() {
            self.update_profile(action);
            return;
        }
        if self.overlay.overlay.is_some() {
            self.update_overlay(action);
            return;
        }
        match action {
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
            Action::OpenProfile => self.open_profile(),
            Action::AddFriend => self.open_friend(),
            Action::FriendDetails => self.open_friend_details(),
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
            .any(|contact| contact.connection_state() == ContactConnectionState::Connecting)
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

    fn device_index(&self, contact: &ContactView) -> usize {
        contact
            .devices
            .iter()
            .position(|device| Some(device.grant) == self.details.device)
            .unwrap_or(0)
    }

    fn open_context_menu(&mut self) {
        let actions = match self.focus {
            Panel::List | Panel::Details => match self.sidebar.tab {
                SidebarTab::Contacts => {
                    let mut actions = vec![
                        (MenuAction::CopyOwnId, "Copy my ID", true),
                        (MenuAction::AddContact, "Add contact", true),
                    ];
                    if let Some(contact) = self.active_contact() {
                        let index = self.device_index(contact);
                        if let Some(device) = contact.devices.get(index) {
                            let reconnect = MenuAction::Reconnect(device.grant);
                            let enabled = Self::menu_action_enabled(&self.data, &reconnect);
                            actions.push((reconnect, "Reconnect", enabled));
                        }
                        let action = MenuAction::RemoveContact(contact.id());
                        let removable = Self::menu_action_enabled(&self.data, &action);
                        actions.push((action, "Remove contact", removable));
                        if let Some(device) = contact.devices.get(index) {
                            if contact.devices.len() > 1 {
                                let next = &contact.devices[(index + 1) % contact.devices.len()];
                                actions.push((
                                    MenuAction::InspectDevice(next.grant),
                                    "Next device",
                                    true,
                                ));
                            }
                            actions.push((
                                MenuAction::CopyDevice(device.grant),
                                "Copy device ID",
                                true,
                            ));
                            if contact.account_id.is_some() {
                                actions.push((
                                    MenuAction::RemoveDevice(
                                        device.grant,
                                        contact.device_label(index),
                                    ),
                                    "Remove device",
                                    true,
                                ));
                            }
                        }
                    }
                    if self.active_contact().is_some() {
                        actions.push((MenuAction::FriendDetails, "Friend details (d)", true));
                    }
                    actions.push((MenuAction::AddFriend, "Add friend (f)", true));
                    actions.push((MenuAction::Profile, "Profile (p)", true));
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
            | MenuAction::Profile
            | MenuAction::AddFriend
            | MenuAction::FriendDetails
            | MenuAction::ShowIdentity
            | MenuAction::AddContact
            | MenuAction::AddRelay => true,
            MenuAction::SetTransportMode(mode) => data.transport_mode.active() != *mode,
            MenuAction::ToggleRelay(url) => data.relays.iter().any(|relay| &relay.url == url),
            MenuAction::RemoveContact(id) => data
                .contacts
                .iter()
                .find(|contact| contact.id() == *id)
                .is_some_and(|contact| {
                    crate::domain::contact::removal_allowed(
                        contact.account_id,
                        contact.connection_state(),
                    )
                }),
            MenuAction::InspectDevice(grant)
            | MenuAction::CopyDevice(grant)
            | MenuAction::RemoveDevice(grant, _)
            | MenuAction::Reconnect(grant) => data
                .contacts
                .iter()
                .find(|row| row.id() == grant.contact)
                .and_then(|row| row.devices.iter().find(|device| device.grant == *grant))
                .is_some_and(|device| {
                    !matches!(action, MenuAction::Reconnect(_))
                        || device.connection_state != ContactConnectionState::Connecting
                }),
            MenuAction::ClearChat(id) => data
                .contacts
                .iter()
                .find(|contact| contact.id() == *id)
                .is_some_and(|contact| {
                    contact.connection_state() != ContactConnectionState::Connecting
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
                            MenuAction::Profile => self.open_profile(),
                            MenuAction::AddFriend => self.open_friend(),
                            MenuAction::FriendDetails => self.open_friend_details(),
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
                            MenuAction::Reconnect(_)
                            | MenuAction::CopyDevice(_)
                            | MenuAction::InspectDevice(_) => {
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

        if let Some(row) = self.data.contacts.iter().find(|contact| {
            contact
                .devices
                .iter()
                .any(|device| device.peer_id == peer_id)
        }) {
            self.select_contact(row.id());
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
            MenuAction::RemoveDevice(grant, _) => {
                self.pending_effect = Some(UiEffect::RemoveDevice(grant))
            }
            MenuAction::InspectDevice(grant) => {
                self.details.device = Some(grant);
                self.details.contacts_scroll = 0;
                self.set_focus(Panel::Details);
            }
            MenuAction::CopyDevice(grant) => {
                let device = self
                    .active_contact()
                    .expect("selected contact")
                    .devices
                    .iter()
                    .find(|device| device.grant == grant)
                    .expect("enabled device action");
                self.pending_effect = Some(UiEffect::CopyText(device.peer_id.as_str().to_owned()));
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
            | MenuAction::Profile
            | MenuAction::AddFriend
            | MenuAction::FriendDetails
            | MenuAction::ShowIdentity
            | MenuAction::AddContact
            | MenuAction::AddRelay => {}
        }
    }

    pub(crate) fn apply_command(&mut self, command: UiCommand) {
        log_ui_command_applied(&command);
        match command {
            UiCommand::Profile(update) => self.apply_profile(update),
            UiCommand::Friend(update) => self.apply_friend(update),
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
            UiCommand::ContactsReplaced(contacts) => self.replace_contacts(contacts),
            UiCommand::ContactAdded(id) => self.select_contact(id),
            UiCommand::ContactAlreadyExists(id) => {
                self.select_contact(id);
                self.status = Some("Contact already exists".to_owned());
            }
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
                        contact.connection_state() == ContactConnectionState::Connecting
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
                contact_id,
                message_id,
                sent_at_unix_ms,
                body,
            } => self.append_outgoing_message(contact_id, message_id, sent_at_unix_ms, body),
            UiCommand::OutgoingSettled {
                contact_id,
                message_id,
                delivery,
            } => self.settle_outgoing_message(contact_id, message_id, delivery),
            UiCommand::SendRejected {
                contact_id,
                message,
            } => {
                let drafts = self.chat.drafts.get_mut(&contact_id);
                let saved = drafts.is_some_and(|drafts| {
                    drafts.rejected();
                    drafts.has_saved()
                });
                self.status = Some(
                    if saved
                        && self.focus == Panel::Chat
                        && self.chat.mode == ChatMode::Insert
                        && self.active_id() == Some(contact_id)
                    {
                        format!("Ctrl+R Switch drafts | {message}")
                    } else {
                        message
                    },
                );
            }
            UiCommand::IncomingMessage {
                contact_id,
                message_id,
                sent_at_unix_ms,
                body,
            } => self.append_incoming_message(contact_id, message_id, sent_at_unix_ms, body),
        }
        if let Some(Overlay::Context(menu)) = &mut self.overlay.overlay {
            for (action, _, enabled) in &mut menu.actions {
                *enabled = Self::menu_action_enabled(&self.data, action);
            }
        }
    }

    fn select_contact(&mut self, id: ContactId) {
        // A pending contact addition must not move relay actions under the
        // Contacts header and hide their disclosure. Keep text editors intact.
        if self.focus != Panel::Chat
            && matches!(
                self.overlay.overlay,
                Some(Overlay::Context(_) | Overlay::Confirm { .. })
            )
        {
            self.overlay.overlay = None;
        }
        if let Some(index) = self
            .data
            .contacts
            .iter()
            .position(|contact| contact.id() == id)
        {
            self.sidebar.contact_index = index;
            self.clear_unread_for_selected_contact();
        }
        self.sidebar.tab = SidebarTab::Contacts;
        self.details.contacts_scroll = 0;
    }

    fn replace_contacts(&mut self, mut contacts: Vec<ContactView>) {
        let active = self.active_id();
        // A whole-contact confirmation must not extend to an unseen grant.
        let selection = active.and_then(|id| contacts.iter().position(|row| row.id() == id));
        let changed = match (self.active_contact(), selection) {
            (Some(old), Some(index)) => {
                let new = &contacts[index];
                old.account_id != new.account_id
                    || old.label() != new.label()
                    || old
                        .devices
                        .iter()
                        .map(|device| device.grant)
                        .ne(new.devices.iter().map(|device| device.grant))
            }
            (None, None) => !contacts.is_empty(),
            _ => true,
        };
        // An accepted event can outlive the row. Preserve counts under its original ID.
        for old in self.data.contacts.drain(..) {
            if old.unread_count > 0 {
                self.chat.retired_unread.insert(old.id(), old.unread_count);
            }
        }
        for row in &mut contacts {
            row.unread_count = self
                .chat
                .retired_unread
                .remove(&row.id())
                .unwrap_or_default();
        }
        self.data.contacts = contacts;
        if let Some(index) = selection {
            self.sidebar.contact_index = index;
        } else {
            self.sidebar.contact_index = self.clamped_contact_index();
            self.clear_unread_for_selected_contact();
            self.chat.mode = ChatMode::Normal;
        }
        if changed {
            self.details.contacts_scroll = 0;
            if self.sidebar.tab == SidebarTab::Contacts
                && matches!(
                    self.overlay.overlay,
                    Some(Overlay::Context(_) | Overlay::Confirm { .. })
                )
            {
                self.overlay.overlay = None;
                self.status = Some("Contact changed. Reopen menu".into());
            }
        }
    }

    fn append_outgoing_message(
        &mut self,
        contact_id: ContactId,
        message_id: MessageId,
        sent_at_unix_ms: i64,
        body: String,
    ) {
        if let Some(drafts) = self.chat.drafts.get_mut(&contact_id) {
            drafts.admitted();
        }
        self.data
            .chats
            .entry(contact_id)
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
        contact_id: ContactId,
        message_id: MessageId,
        delivery: DeliveryState,
    ) {
        let Some(messages) = self.data.chats.get_mut(&contact_id) else {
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
        contact_id: ContactId,
        message_id: MessageId,
        sent_at_unix_ms: i64,
        body: String,
    ) {
        let active = self.active_id() == Some(contact_id);
        self.data
            .chats
            .entry(contact_id)
            .or_default()
            .push(MessageView {
                message_id,
                sender: MessageSender::Contact,
                timestamp: utc_time_label(sent_at_unix_ms),
                body,
                delivery: None,
            });
        if !active {
            let count = match self
                .data
                .contacts
                .iter_mut()
                .find(|row| row.id() == contact_id)
            {
                Some(row) => &mut row.unread_count,
                None => self.chat.retired_unread.entry(contact_id).or_default(),
            };
            *count = count.saturating_add(1);
        }
    }

    fn submit_draft(&mut self) {
        let Some((contact_id, state)) = self
            .active_contact()
            .map(|row| (row.id(), row.connection_state()))
        else {
            return;
        };
        let drafts = self
            .chat
            .drafts
            .get_mut(&contact_id)
            .expect("a visible draft is required for submission");
        if drafts.pending() {
            return;
        }
        match state {
            ContactConnectionState::Connecting => {
                self.status = Some("Checking device connections".to_owned());
                return;
            }
            ContactConnectionState::NotConnected => {
                self.status = Some("No device is connected".to_owned());
                return;
            }
            ContactConnectionState::Connected => {}
        }
        self.status = None;
        let body = drafts.submit();
        self.pending_effect = Some(UiEffect::SendText { contact_id, body });
    }

    fn clear_unread_for_selected_contact(&mut self) {
        let index = self.clamped_contact_index();
        if let Some(contact) = self.data.contacts.get_mut(index) {
            contact.unread_count = 0;
        }
    }
}

fn log_ui_command_applied(command: &UiCommand) {
    let (event, fields) = match command {
        UiCommand::Profile(_) => ("ui_command_profile_applied", LogFields::default()),
        UiCommand::Friend(_) => ("ui_command_friend_applied", LogFields::default()),
        UiCommand::ContactAdded(id) => ("ui_command_contact_added_applied", contact_log(*id)),
        UiCommand::ContactAlreadyExists(id) => (
            "ui_command_contact_already_exists_applied",
            contact_log(*id),
        ),
        UiCommand::ContactsReplaced(rows) => (
            "ui_command_contacts_replaced_applied",
            LogFields::default().detail("contact_count", rows.len().to_string()),
        ),
        UiCommand::RelaysReplaced(relays) => (
            "ui_command_relays_replaced_applied",
            LogFields::default().detail("relay_count", relays.len().to_string()),
        ),
        UiCommand::TransportModeChanged(mode) => (
            "ui_command_transport_mode_changed_applied",
            LogFields::default().detail("path_mode", mode.as_str()),
        ),
        UiCommand::ClearChat(contact_id) => {
            ("ui_command_clear_chat_applied", contact_log(*contact_id))
        }
        UiCommand::ShowStatus(message) => (
            "ui_command_show_status_applied",
            LogFields::default().detail("message_bytes", message.len().to_string()),
        ),
        UiCommand::SettingsError(_) => ("ui_command_settings_error_applied", LogFields::default()),
        UiCommand::SettingsBlocked(_) => {
            ("ui_command_settings_blocked_applied", LogFields::default())
        }
        UiCommand::OutgoingQueued {
            contact_id,
            message_id,
            sent_at_unix_ms,
            body,
        } => (
            "ui_command_outgoing_queued_applied",
            contact_log(*contact_id)
                .message(message_id)
                .body_bytes(body.len())
                .sent_at(*sent_at_unix_ms),
        ),
        UiCommand::OutgoingSettled {
            contact_id,
            message_id,
            delivery,
        } => (
            "ui_command_outgoing_settled_applied",
            contact_log(*contact_id)
                .message(message_id)
                .status(delivery.as_str()),
        ),
        UiCommand::SendRejected {
            contact_id,
            message,
        } => (
            "ui_command_send_rejected_applied",
            contact_log(*contact_id).detail("message_bytes", message.len().to_string()),
        ),
        UiCommand::IncomingMessage {
            contact_id,
            message_id,
            sent_at_unix_ms,
            body,
        } => (
            "ui_command_incoming_message_applied",
            contact_log(*contact_id)
                .message(message_id)
                .body_bytes(body.len())
                .sent_at(*sent_at_unix_ms),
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

    use crate::{
        domain::connection::{ContactRecovery, SelectedPath},
        tui::tests::contact,
    };

    fn connected(index: u8) -> ContactView {
        let mut row = contact(index);
        row.devices[0].connection_state = ContactConnectionState::Connected;
        row
    }

    fn grouped() -> ContactView {
        let mut row = connected(21);
        row.account_id = Some(crate::tui::tests::account_id());
        let mut second = contact(22).devices.remove(0);
        second.grant.contact = row.id();
        row.devices.push(second);
        row
    }

    fn connection_state_changed(index: u8, state: ContactConnectionState) -> UiCommand {
        let mut row = contact(index);
        row.devices[0].connection_state = state;
        UiCommand::ContactsReplaced(vec![row])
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
            vec![
                "Copy my ID",
                "Add contact",
                "Add friend (f)",
                "Profile (p)",
                "My identity"
            ]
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
        let mut app = app_with_own_peer_and_contacts(own, vec![contact(14)]);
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
            account_id: app.data.profile.account,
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
    fn upgrade_and_reordering_preserve_pending_and_editable_drafts() {
        let id = contact(21).id();
        let other = contact(23);
        let mut app = app_with_contacts(vec![connected(21), other.clone()]);
        app.apply_command(incoming(id, "earlier"));
        app.apply_command(incoming(id, "later"));
        enter_draft(&mut app, "submitted");
        app.update(Action::Navigate(-1));
        app.update(Action::SubmitDraft);
        assert_eq!(
            app.take_effect(),
            Some(UiEffect::SendText {
                contact_id: id,
                body: "submitted".into()
            })
        );
        app.update(Action::Paste("next".into()));
        app.update(Action::MoveCursor(-1));
        use crate::domain::contact::{Alias, ContactKind, LocalContact};
        let upgraded = ContactView::new(
            LocalContact {
                id,
                alias: Some(Alias::new(other.label().to_owned()).unwrap()),
                kind: ContactKind::Verified(crate::tui::tests::account_id()),
            },
            grouped().devices,
            false,
            &peer_id_for_test(21),
        );
        app.apply_command(UiCommand::ContactsReplaced(vec![other, upgraded]));
        assert_eq!(app.active_id(), Some(id));
        assert_eq!(app.sidebar_props().selected, 1);
        assert_eq!(app.chat_props().messages.len(), 2);
        assert_eq!(app.chat_props().scroll_offset, 1);
        assert!(app.chat.drafts[&id].pending());
        app.apply_command(UiCommand::SendRejected {
            contact_id: id,
            message: "busy".into(),
        });
        assert_eq!(app.chat_props().draft, "next");
        assert_eq!(app.chat_props().cursor, 3);
        app.update(Action::SwitchDraft);
        assert_eq!(app.chat_props().draft, "submitted");
        app.update(Action::SwitchDraft);
        assert_eq!(app.chat_props().cursor, 3);
    }

    #[test]
    fn submit_emits_send_effect_but_keeps_draft_until_queue_admission() {
        let mut app = app_with_contacts(vec![connected(1)]);
        enter_draft(&mut app, "hello");
        app.update(Action::SubmitDraft);
        assert_eq!(
            app.take_effect(),
            Some(UiEffect::SendText {
                contact_id: contact(1).id(),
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
        let mut app = app_with_contacts(vec![connected(32)]);
        enter_draft(&mut app, "one");
        app.update(Action::SubmitDraft);
        assert!(matches!(app.take_effect(), Some(UiEffect::SendText { .. })));
        app.update(Action::Paste("one👋".into()));
        app.update(Action::MoveCursor(-1));
        app.apply_command(UiCommand::OutgoingQueued {
            contact_id: contact(32).id(),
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
        let mut app = app_with_contacts(vec![connected(33)]);
        enter_draft(&mut app, "👋");
        app.update(Action::SubmitDraft);
        assert!(matches!(app.take_effect(), Some(UiEffect::SendText { .. })));
        app.update(Action::Paste("abc".into()));
        app.update(Action::MoveCursor(-1));
        app.update(Action::SubmitDraft);
        let rejection = UiCommand::SendRejected {
            contact_id: contact(33).id(),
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
            contact_id: contact(33).id(),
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
        let mut app = app_with_contacts(vec![contact(1)]);
        enter_draft(&mut app, "hello");
        app.update(Action::SubmitDraft);
        assert_eq!(app.take_effect(), None);
        assert_eq!(app.chat_props().draft, "hello");
        assert_eq!(app.status(), Some("No device is connected"));
    }

    #[test]
    fn contact_added_and_duplicate_use_the_same_selection_rule() {
        let id = contact(30).id();
        let mut app = app_with_own_peer(peer_id_for_test(31));
        app.sidebar.tab = SidebarTab::Relays;
        app.details.contacts_scroll = 7;

        app.apply_command(UiCommand::ContactsReplaced(vec![contact(30)]));
        app.apply_command(UiCommand::ContactAdded(id));
        app.apply_command(UiCommand::ContactAlreadyExists(id));

        assert_eq!(app.sidebar.contact_index, 0);
        assert_eq!(app.sidebar.tab, SidebarTab::Contacts);
        assert_eq!(app.details.contacts_scroll, 0);
    }

    #[test]
    fn settlement_only_updates_an_existing_local_message() {
        let id = contact(33).id();
        let message_id = MessageId::new([33; 16]);
        let mut app = app_with_contacts(vec![contact(33)]);

        app.apply_command(UiCommand::OutgoingQueued {
            contact_id: id,
            message_id,
            sent_at_unix_ms: 0,
            body: "hello".into(),
        });

        app.apply_command(UiCommand::OutgoingSettled {
            contact_id: id,
            message_id,
            delivery: DeliveryState::Delivered,
        });

        assert_eq!(
            app.data.chats[&id][0].delivery,
            Some(DeliveryState::Delivered)
        );

        let missing = contact(34).id();
        app.apply_command(UiCommand::OutgoingSettled {
            contact_id: missing,
            message_id,
            delivery: DeliveryState::Failed,
        });
        assert!(!app.data.chats.contains_key(&missing));
    }

    #[test]
    fn incoming_for_inactive_contact_increments_unread_until_that_contact_is_selected() {
        let id = grouped().id();
        let mut app = app_with_contacts(vec![grouped(), contact(1)]);
        enter_draft(&mut app, "saved");
        app.update(Action::FocusList);
        app.update(Action::Navigate(1));
        app.apply_command(incoming(id, "primary"));
        app.apply_command(UiCommand::ContactsReplaced(vec![contact(1), grouped()]));
        app.apply_command(incoming(id, "linked"));
        assert_eq!(app.data.contacts[1].unread_count, 2);
        assert!(app.chat_props().messages.is_empty());
        app.update(Action::Navigate(1));
        assert_eq!(app.data.contacts[1].unread_count, 0);
        assert_eq!(app.chat_props().draft, "saved");
        assert_eq!(
            app.chat_props()
                .messages
                .iter()
                .map(|m| m.body.as_str())
                .collect::<Vec<_>>(),
            ["primary", "linked"]
        );
    }

    #[test]
    fn send_rejected_preserves_draft_and_clears_pending_admission() {
        let id = contact(1).id();
        let mut app = app_with_contacts(vec![connected(1)]);
        enter_draft(&mut app, "hello");
        app.update(Action::SubmitDraft);
        assert!(matches!(app.take_effect(), Some(UiEffect::SendText { .. })));
        app.apply_command(UiCommand::SendRejected {
            contact_id: id,
            message: "Message queue is full".into(),
        });
        assert_eq!(app.chat_props().draft, "hello");
        assert!(!app.chat.drafts[&id].pending());
        assert_eq!(app.status(), Some("Message queue is full"));
        app.update(Action::SubmitDraft);
        assert!(matches!(app.take_effect(), Some(UiEffect::SendText { .. })));
        assert_eq!(app.status(), None);
    }

    #[test]
    fn recovery_never_resubmits_or_confirms_an_unconfirmed_message() {
        let id = contact(35).id();
        let message_id = MessageId::new([35; 16]);
        let mut app = app_with_contacts(vec![connected(35)]);
        enter_draft(&mut app, "hello");
        app.update(Action::SubmitDraft);
        assert!(matches!(app.take_effect(), Some(UiEffect::SendText { .. })));
        app.apply_command(UiCommand::OutgoingQueued {
            contact_id: id,
            message_id,
            sent_at_unix_ms: 0,
            body: "hello".into(),
        });
        app.apply_command(UiCommand::OutgoingSettled {
            contact_id: id,
            message_id,
            delivery: DeliveryState::Unconfirmed,
        });
        for state in [
            ContactConnectionState::Connecting,
            ContactConnectionState::Connected,
        ] {
            app.apply_command(connection_state_changed(35, state));
        }
        app.update(Action::SubmitDraft);
        assert_eq!(app.take_effect(), None);
        app.apply_command(UiCommand::OutgoingSettled {
            contact_id: id,
            message_id,
            delivery: DeliveryState::Delivered,
        });
        assert_eq!(
            app.data.chats[&id][0].delivery,
            Some(DeliveryState::Unconfirmed)
        );
    }

    #[test]
    fn stale_outgoing_settled_does_not_create_a_message() {
        let mut app = app_with_contacts(vec![contact(1)]);
        app.apply_command(UiCommand::OutgoingSettled {
            contact_id: contact(1).id(),
            message_id: MessageId::new([9; 16]),
            delivery: DeliveryState::Delivered,
        });
        assert!(!app.data.chats.contains_key(&contact(1).id()));
    }

    #[test]
    fn late_accepted_text_and_settlement_remain_in_the_retired_conversation() {
        let mut app = app_with_contacts(vec![connected(32)]);
        let id = contact(32).id();
        let message_id = MessageId::new([3; 16]);
        app.apply_command(UiCommand::OutgoingQueued {
            contact_id: id,
            message_id,
            sent_at_unix_ms: 0,
            body: "local".into(),
        });
        app.apply_command(UiCommand::ContactsReplaced(vec![contact(33)]));
        app.apply_command(incoming(id, "late"));
        app.apply_command(UiCommand::OutgoingSettled {
            contact_id: id,
            message_id,
            delivery: DeliveryState::Delivered,
        });
        assert!(app.chat_props().messages.is_empty());
        assert_eq!(app.data.contacts.len(), 1);
        assert_eq!(app.data.contacts[0].unread_count, 0);
        assert_eq!(
            app.data.chats[&id][0].delivery,
            Some(DeliveryState::Delivered)
        );
        assert_eq!(app.data.chats[&id][1].delivery, None);
        app.apply_command(UiCommand::ContactsReplaced(vec![contact(33), contact(32)]));
        assert_eq!(app.data.contacts[1].unread_count, 1);
        app.update(Action::Navigate(1));
        assert_eq!(app.chat_props().messages[1].body, "late");
    }

    #[test]
    fn late_receipt_after_regrant_does_not_settle_a_newer_send_or_an_incoming_id() {
        let a = connected(32);
        let id = a.id();
        let mut b = connected(33);
        b.devices[0].peer_id = a.devices[0].peer_id.clone();
        let mut app = app_with_contacts(vec![a.clone()]);
        let queued = |byte| UiCommand::OutgoingQueued {
            contact_id: id,
            message_id: MessageId::new([byte; 16]),
            sent_at_unix_ms: 0,
            body: format!("submission {byte}"),
        };
        app.apply_command(incoming(id, "remote with matching ID"));
        app.apply_command(queued(3));
        app.apply_command(UiCommand::ContactsReplaced(vec![b.clone()]));
        let mut fresh = a;
        fresh.devices[0].grant.id = crate::domain::contact::GrantId::new(34).unwrap();
        b.devices[0] = contact(35).devices.remove(0);
        b.devices[0].grant.contact = b.id();
        app.apply_command(UiCommand::ContactsReplaced(vec![b.clone(), fresh]));
        app.apply_command(queued(4));
        app.apply_command(incoming(id, "late"));
        app.apply_command(UiCommand::OutgoingSettled {
            contact_id: id,
            message_id: MessageId::new([3; 16]),
            delivery: DeliveryState::UnknownContact,
        });
        assert_eq!(app.active_contact(), Some(&b));
        assert!(app.chat_props().messages.is_empty());
        assert_eq!(app.data.contacts[1].unread_count, 1);
        assert!(!app.data.contacts[1].approval_required);
        let messages = &app.data.chats[&id];
        assert_eq!(
            messages
                .iter()
                .map(|message| message.delivery)
                .collect::<Vec<_>>(),
            [
                None,
                Some(DeliveryState::UnknownContact),
                Some(DeliveryState::Pending),
                None
            ]
        );
        assert_eq!(messages[3].body, "late");
    }

    #[test]
    fn clear_chat_for_missing_contact_does_not_recreate_history() {
        let missing = contact(36).id();
        let mut app = app_with_contacts(Vec::new());

        app.apply_command(UiCommand::ClearChat(missing));

        assert!(!app.data.chats.contains_key(&missing));
        assert!(!app.chat.scroll.contains_key(&missing));
    }

    #[test]
    fn clear_chat_while_connecting_keeps_history() {
        let peer = contact(37).id();
        let mut app = TuiApp::demo();
        app.apply_command(connection_state_changed(
            37,
            ContactConnectionState::Connecting,
        ));
        seed_chat(&mut app, &peer, "keep me");

        app.apply_command(UiCommand::ClearChat(peer));

        assert_eq!(app.data.chats[&peer].len(), 1);
        assert_eq!(app.data.chats[&peer][0].body, "keep me");
    }

    #[test]
    fn open_clear_chat_menu_blocks_after_connected_becomes_connecting() {
        let peer = contact(38).id();
        let mut app = app_with_contacts(vec![connected(38)]);
        seed_chat(&mut app, &peer, "keep me");
        app.focus = Panel::Chat;

        app.update(Action::OpenContextMenu);
        app.apply_command(connection_state_changed(
            38,
            ContactConnectionState::Connecting,
        ));
        app.update(Action::Activate);

        assert!(matches!(app.overlay.overlay, Some(Overlay::Context(_))));
        assert_eq!(app.data.chats[&peer].len(), 1);
    }

    /// A disconnected contact must expose a working explicit reconnect action.
    #[test]
    fn disconnected_contact_menu_requests_an_immediate_reconnect() {
        let grant = contact(60).devices[0].grant;
        let mut app = app_with_contacts(vec![contact(60)]);

        app.update(Action::OpenContextMenu);
        app.update(Action::Navigate(2));
        app.update(Action::Activate);

        assert!(app.overlay.overlay.is_none());
        assert_eq!(app.take_effect(), Some(UiEffect::RetryContact(grant)));
    }

    #[test]
    fn connecting_grant_can_be_withdrawn_without_waiting_for_a_handshake() {
        let mut contact = grouped();
        let id = contact.id();
        contact.devices[0].connection_state = ContactConnectionState::Connecting;
        let mut app = app_with_contacts(vec![contact]);
        app.update(Action::OpenContextMenu);
        app.update(Action::Navigate(3));
        app.update(Action::Activate);
        app.update(Action::Navigate(1));
        app.update(Action::Activate);
        assert_eq!(app.take_effect(), Some(UiEffect::RemoveContact(id)));
    }

    #[test]
    fn connected_contact_can_request_recovery_unless_a_dial_is_in_progress() {
        let grant = contact(61).devices[0].grant;
        let mut app = app_with_contacts(vec![connected(61)]);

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
        assert_eq!(action, &MenuAction::Reconnect(grant));

        app.update(Action::Navigate(2));
        app.update(Action::Activate);
        assert_eq!(app.take_effect(), Some(UiEffect::RetryContact(grant)));
        app.update(Action::OpenContextMenu);
        app.update(Action::Navigate(2));
        app.apply_command(connection_state_changed(
            61,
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
        let mut row = contact(62);
        let mut app = TuiApp::demo();
        let next_dial_at = Instant::now() + Duration::from_secs(4);

        row.devices[0].recovery = ContactRecovery {
            dial_failures: 2,
            next_dial_at: Some(next_dial_at),
            last_dial_error: Some("dial failed".to_owned()),
        };
        app.apply_command(UiCommand::ContactsReplaced(vec![row]));
        let recovery = &app.data.contacts[0].devices[0].recovery;
        assert_eq!(recovery.dial_failures, 2);
        assert!(recovery.is_retrying());
        assert_eq!(recovery.next_dial_at, Some(next_dial_at));
        app.apply_command(UiCommand::ContactsReplaced(vec![connected(62)]));
        assert_eq!(
            app.data.contacts[0].devices[0].recovery,
            ContactRecovery::idle()
        );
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
        app.apply_command(UiCommand::ContactsReplaced(vec![contact(70)]));
        app.apply_command(UiCommand::ContactAdded(contact(70).id()));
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
        let peer = contact(39).id();
        let mut app = TuiApp::demo();
        app.apply_command(connection_state_changed(
            39,
            ContactConnectionState::Connecting,
        ));
        seed_chat(&mut app, &peer, "clear me");
        app.focus = Panel::Chat;

        app.update(Action::OpenContextMenu);
        app.apply_command(connection_state_changed(
            39,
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
    fn inspection_copy_reconnect_and_removal_are_scoped_to_the_displayed_grant() {
        let row = grouped();
        let second = row.devices[1].clone();
        let mut app = app_with_contacts(vec![row.clone()]);
        enter_draft(&mut app, "retained");
        app.update(Action::FocusList);
        let activate = |app: &mut TuiApp, index| {
            app.update(Action::OpenContextMenu);
            app.update(Action::Navigate(index));
            app.update(Action::Activate);
        };
        activate(&mut app, 4);
        assert_eq!(app.details_props().device_index, 1);
        activate(&mut app, 5);
        assert_eq!(
            app.take_effect(),
            Some(UiEffect::CopyText(second.peer_id.as_str().into()))
        );
        activate(&mut app, 2);
        assert_eq!(
            app.take_effect(),
            Some(UiEffect::RetryContact(second.grant))
        );
        activate(&mut app, 6);
        app.update(Action::Navigate(1));
        app.update(Action::Activate);
        assert_eq!(
            app.take_effect(),
            Some(UiEffect::RemoveDevice(second.grant))
        );
        activate(&mut app, 6);
        app.update(Action::Navigate(1));
        let mut remaining = row;
        remaining.devices.pop();
        app.apply_command(UiCommand::ContactsReplaced(vec![remaining.clone()]));
        app.update(Action::Activate);
        assert_eq!(app.take_effect(), None);
        assert_eq!(app.details_props().device_index, 0);
        assert_eq!(app.chat_props().draft, "retained");
        assert_eq!(app.active_contact(), Some(&remaining));
    }

    #[test]
    fn enriched_connection_updates_apply_path_and_retain_duration_across_path_migration() {
        let mut row = connected(41);
        let mut app = TuiApp::demo();
        let since = Instant::now();

        row.devices[0].connected_since = Some(since);
        row.devices[0].selected_path = SelectedPath::new(
            crate::domain::connection::SelectedPathKind::Relay,
            Some("relay:https://relay.example.test.".into()),
        );
        app.apply_command(UiCommand::ContactsReplaced(vec![row.clone()]));
        assert_eq!(
            app.data.contacts[0].devices[0].selected_path.kind,
            crate::domain::connection::SelectedPathKind::Relay
        );
        assert_eq!(app.data.contacts[0].devices[0].connected_since, Some(since));
        row.devices[0].selected_path = SelectedPath::new(
            crate::domain::connection::SelectedPathKind::DirectIp,
            Some("ip:192.0.2.10:44321".into()),
        );
        app.apply_command(UiCommand::ContactsReplaced(vec![row]));
        assert_eq!(
            app.data.contacts[0].devices[0].selected_path.kind,
            crate::domain::connection::SelectedPathKind::DirectIp
        );
        assert_eq!(
            app.data.contacts[0].devices[0]
                .selected_path
                .remote_address
                .as_deref(),
            Some("ip:192.0.2.10:44321")
        );
        assert_eq!(app.data.contacts[0].devices[0].connected_since, Some(since));

        let props = app.details_props();
        assert!(props.connected_for.is_some());

        app.apply_command(connection_state_changed(
            41,
            ContactConnectionState::NotConnected,
        ));
        assert_eq!(
            app.data.contacts[0].devices[0].selected_path,
            SelectedPath::unknown()
        );
        assert!(app.data.contacts[0].devices[0].connected_since.is_none());
        assert!(app.details_props().connected_for.is_none());
    }

    #[test]
    fn connecting_animation_advances_only_while_a_contact_is_connecting() {
        let mut app = TuiApp::demo();
        app.apply_command(connection_state_changed(
            1,
            ContactConnectionState::Connecting,
        ));

        assert_eq!(app.sidebar_props().connecting_frame, 0);
        app.advance_connecting_animation();
        assert_eq!(app.sidebar_props().connecting_frame, 1);

        for _ in 0..CONNECTING_FRAME_COUNT - 1 {
            app.advance_connecting_animation();
        }
        assert_eq!(app.sidebar_props().connecting_frame, 0);

        app.apply_command(connection_state_changed(
            1,
            ContactConnectionState::Connected,
        ));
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
        let first = contact(18);
        let second = contact(19);
        app.apply_command(UiCommand::ContactsReplaced(vec![
            first.clone(),
            second.clone(),
        ]));
        app.apply_command(UiCommand::ContactAdded(second.id()));
        let props = app.sidebar_props();
        assert_eq!(props.contacts, [first, second]);
        assert_eq!(props.selected, 1);
    }

    fn enter_draft(app: &mut TuiApp, body: &str) {
        app.focus = Panel::Chat;
        app.update(Action::EnterInsert);
        for ch in body.chars() {
            app.update(Action::InsertChar(ch));
        }
    }

    fn seed_chat(app: &mut TuiApp, peer: &ContactId, body: &str) {
        app.data.chats.insert(
            *peer,
            vec![MessageView {
                message_id: MessageId::new([7; 16]),
                sender: MessageSender::Local,
                timestamp: "00:00 UTC".into(),
                body: body.into(),
                delivery: Some(DeliveryState::Delivered),
            }],
        );
    }

    fn incoming(contact_id: ContactId, body: &str) -> UiCommand {
        UiCommand::IncomingMessage {
            contact_id,
            message_id: MessageId::new([3; 16]),
            sent_at_unix_ms: 0,
            body: body.into(),
        }
    }
}
