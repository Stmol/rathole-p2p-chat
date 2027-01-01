//! Temporary component-local state that is not part of [`super::super::model::TuiData`].
//!
//! Keeping selection, drafts, scroll offsets, and modal state here lets the
//! renderer receive immutable props while `TuiApp` remains the sole mutation
//! point for shared TUI data.

use std::collections::BTreeMap;

use crate::domain::contact::{ContactId, Grant};
use crate::tui::action::{ChatMode, SidebarTab};

use super::{editor::TextEditor, overlay::Overlay};

pub(crate) mod friend;
pub(crate) mod profile;
pub(crate) mod settings;

/// Number of glyphs used by the sidebar connecting animation.
pub(crate) const CONNECTING_FRAME_COUNT: usize = 4;

/// Sidebar tab/selection and connection-animation state.
#[derive(Debug)]
pub(crate) struct SidebarState {
    /// Currently selected contacts/relays tab.
    pub tab: SidebarTab,
    /// Selected contact row index.
    pub contact_index: usize,
    /// Selected relay row index.
    pub relay_index: usize,
    /// Current animation frame index.
    pub connecting_frame: usize,
}

impl Default for SidebarState {
    fn default() -> Self {
        Self {
            tab: SidebarTab::Contacts,
            contact_index: 0,
            relay_index: 0,
            connecting_frame: 0,
        }
    }
}

/// One editable draft and one other editor per contact. Only admission can
/// discard a submitted editor. A refused editor can be swapped back manually.
#[derive(Debug, Default)]
pub(crate) struct Drafts {
    current: TextEditor,
    other: OtherDraft,
}

#[derive(Debug, Default)]
enum OtherDraft {
    #[default]
    Empty,
    Pending(TextEditor),
    Saved(TextEditor),
}

impl Drafts {
    /// Keep a read-only preview until typing starts in the fresh editor.
    pub fn visible(&self) -> &TextEditor {
        match &self.other {
            OtherDraft::Pending(editor) if self.current.text().is_empty() => editor,
            _ => &self.current,
        }
    }

    pub fn editor(&mut self) -> &mut TextEditor {
        &mut self.current
    }

    pub fn pending(&self) -> bool {
        matches!(self.other, OtherDraft::Pending(_))
    }

    pub fn has_saved(&self) -> bool {
        matches!(self.other, OtherDraft::Saved(_))
    }

    pub fn switch(&mut self) {
        if let OtherDraft::Saved(other) = &mut self.other {
            std::mem::swap(&mut self.current, other);
            if other.text().is_empty() {
                self.other = OtherDraft::Empty;
            }
        }
    }

    /// Reserve the submitted text until admission. The saved editor, if
    /// present, becomes editable again while the application decides.
    pub fn submit(&mut self) -> String {
        assert!(!self.pending() && !self.current.text().is_empty());
        let body = self.current.text().to_owned();
        let submitted = std::mem::take(&mut self.current);
        if let OtherDraft::Saved(saved) =
            std::mem::replace(&mut self.other, OtherDraft::Pending(submitted))
        {
            self.current = saved;
        }
        body
    }

    pub fn admitted(&mut self) {
        if self.pending() {
            self.other = OtherDraft::Empty;
        }
    }

    pub fn rejected(&mut self) {
        if let OtherDraft::Pending(submitted) = &mut self.other {
            let submitted = std::mem::take(submitted);
            if self.current.text().is_empty() {
                self.current = submitted;
                self.other = OtherDraft::Empty;
            } else {
                self.other = OtherDraft::Saved(submitted);
            }
        }
    }
}

/// Draft, cursor, transcript scroll, and send-gating state for chats.
#[derive(Debug)]
pub(crate) struct ChatState {
    /// Current composer mode.
    pub mode: ChatMode,
    /// Whether the insert cursor is visibly highlighted.
    pub cursor_visible: bool,
    /// Per-contact draft editors.
    pub drafts: BTreeMap<ContactId, Drafts>,
    /// Per-contact transcript scroll offsets.
    pub scroll: BTreeMap<ContactId, usize>,
    pub retired_unread: BTreeMap<ContactId, usize>,
}
impl Default for ChatState {
    fn default() -> Self {
        Self {
            mode: ChatMode::Normal,
            cursor_visible: true,
            drafts: BTreeMap::new(),
            scroll: BTreeMap::new(),
            retired_unread: BTreeMap::new(),
        }
    }
}

/// Independent scroll offsets for contact and relay details documents.
#[derive(Debug, Default)]
pub(crate) struct DetailsState {
    /// Device under inspection only. Sending never consults this selection.
    pub device: Option<Grant>,
    /// Scroll offset for contact details.
    pub contacts_scroll: u16,
    /// Scroll offset for relay details.
    pub relays_scroll: u16,
}

/// Currently open overlay, if any.
#[derive(Debug, Default)]
pub(crate) struct OverlayState {
    pub settings: Option<settings::SettingsState>,
    pub applying_settings: Option<settings::PendingSettings>,
    pub friend: Option<friend::FriendState>,
    pub profile: Option<profile::ProfileState>,
    pub last_request: u64,
    /// Modal/menu state rendered above the base panels.
    pub overlay: Option<Overlay>,
    /// An asynchronous failure must leave any newly opened editor intact.
    pub settings_error: Option<SettingsError>,
}

#[derive(Debug)]
pub(crate) struct SettingsError {
    pub message: String,
    pub scroll: u16,
}
