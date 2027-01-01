//! Immutable, typed inputs passed from [`super::super::app::TuiApp`] to the
//! individual renderers.
//!
//! Props deliberately borrow only the data needed for one frame. A component
//! cannot inspect or mutate the application orchestrator through these values.

use std::time::Duration;

use crate::tui::{
    action::{ChatMode, Panel, SidebarTab},
    components::overlay::Overlay,
    model::{ContactView, MessageView, RelayView, TransportMode, TuiData},
};

/// Data required to render the sidebar tabs and list.
pub(crate) struct SidebarProps<'a> {
    /// Whether the sidebar owns keyboard focus.
    pub focused: bool,
    /// Currently selected contacts/relays tab.
    pub tab: SidebarTab,
    /// Contact rows visible to the renderer.
    pub contacts: &'a [ContactView],
    /// Relay rows visible to the renderer.
    pub relays: &'a [RelayView],
    /// Warn when the running policy can no longer be compared with disk.
    pub transport_mode: TransportMode,
    /// Requested selection index for the active list.
    pub selected: usize,
    /// Current frame of the connecting animation.
    pub connecting_frame: usize,
}

/// Data required to render one transcript and composer.
pub(crate) struct ChatProps<'a> {
    /// Whether the chat panel owns keyboard focus.
    pub focused: bool,
    /// Current composer mode.
    pub mode: ChatMode,
    /// Whether the composer cursor should be highlighted.
    pub cursor_visible: bool,
    /// Currently selected contact, if any.
    pub contact: Option<&'a ContactView>,
    /// In-memory transcript of the selected contact.
    pub messages: &'a [MessageView],
    /// Current draft text of the selected contact.
    pub draft: &'a str,
    /// Character index of the composer cursor within the draft.
    pub cursor: usize,
    /// Transcript rows kept above the newest message.
    pub scroll_offset: usize,
}

/// Data required to render contact or relay details.
pub(crate) struct DetailsProps<'a> {
    /// Whether the details panel owns keyboard focus.
    pub focused: bool,
    /// Active sidebar dataset.
    pub tab: SidebarTab,
    /// Selected contact, when the contacts tab is active.
    pub contact: Option<&'a ContactView>,
    pub device_index: usize,
    /// Selected relay, when the relays tab is active.
    pub relay: Option<&'a RelayView>,
    /// Transport mode the live endpoint is actually bound with.
    ///
    /// Distinct from a contact's observed selected path: the mode is the local
    /// policy input, while the selected path is what Iroh currently uses.
    pub transport_mode: TransportMode,
    /// Live elapsed logical connection duration derived at the composition boundary.
    pub connected_for: Option<Duration>,
    /// Scroll offset of the active details document.
    pub scroll: u16,
}

/// Data required to render the footer hint or status line.
pub(crate) struct FooterProps<'a> {
    /// Identifies the subject of a notice even while another chat has focus.
    pub contact_label: Option<String>,
    pub sidebar_tab: SidebarTab,
    /// Current panel focus.
    pub focus: Panel,
    /// Current chat composer mode.
    pub chat_mode: ChatMode,
    /// Optional status message, which takes precedence over the key hints.
    pub status: Option<&'a str>,
}

/// Data required to render an overlay above the current frame.
pub(crate) struct OverlayProps<'a> {
    /// Contact bound to the pending confirmation.
    pub contact: Option<&'a ContactView>,
    /// Panel that opened the overlay.
    pub focus: Panel,
    /// Sidebar tab, which selects the menu label set.
    pub sidebar_tab: SidebarTab,
    /// Persistence and active mode for the Relays menu.
    pub transport_mode: TransportMode,
    /// Active overlay state, if one is open.
    pub overlay: Option<&'a Overlay>,
}

/// Input-only context consumed by the pure key mapping.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct InputContext {
    pub sidebar_tab: SidebarTab,
    /// Currently focused panel.
    pub focus: Panel,
    /// Current composer mode.
    pub chat_mode: ChatMode,
    /// Whether an open overlay traps normal navigation.
    pub overlay_open: bool,
    pub form_open: bool,
    /// Whether the active overlay accepts text entry.
    pub overlay_text_entry: bool,
}

/// Returns the selected contact row with the index clamped to the list.
pub(crate) fn selected_contact(data: &TuiData, index: usize) -> Option<&ContactView> {
    data.contacts
        .get(index.min(data.contacts.len().saturating_sub(1)))
}

/// Returns the selected relay row with the index clamped to the list.
pub(crate) fn selected_relay(data: &TuiData, index: usize) -> Option<&RelayView> {
    data.relays
        .get(index.min(data.relays.len().saturating_sub(1)))
}
