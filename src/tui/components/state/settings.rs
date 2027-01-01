//! Draft URLs never enter Debug, history or the terminal. The review keeps
//! the original settings revision until the user cancels or confirms.
use super::TextEditor;
use crate::{
    domain::{
        nostr::{NostrEdit, NostrPolicy},
        relay::{IrohEdit, RelaySource, SettingsRevision},
    },
    network::chat::IrohPathMode,
    tui::components::form::Viewport,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Network {
    Iroh,
    Nostr,
}

/// Navigation can abandon the return location without cancelling a write.
/// Never retain a submitted draft or a reusable confirmation.
#[derive(Debug)]
pub(crate) enum PendingSettings {
    Iroh { menu_index: usize },
    Nostr { row: usize },
    Detached,
}

pub(crate) enum Page {
    Discovery,
    Entry(Network, TextEditor),
    Invalid(Network, String),
    Mode(IrohPathMode),
    Iroh(IrohEdit, String),
    Nostr(NostrEdit, String),
}

pub(crate) struct SettingsState {
    pub revision: SettingsRevision,
    pub page: Page,
    /// Nostr row or originating Iroh menu item, retained through review.
    pub selected: usize,
    /// Full-screen discovery hides the footer until the user leaves.
    pub saved: bool,
    pub viewport: Option<Viewport>,
    pub scroll: Option<usize>,
}
impl std::fmt::Debug for SettingsState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SettingsState")
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}
impl SettingsState {
    pub fn new(revision: SettingsRevision, page: Page, selected: usize) -> Self {
        Self {
            revision,
            page,
            selected,
            saved: false,
            viewport: None,
            scroll: None,
        }
    }
    pub fn editing(&self) -> bool {
        matches!(self.page, Page::Entry(..))
    }

    pub fn can_remove(&self, policy: &NostrPolicy) -> bool {
        policy
            .rows()
            .get(self.selected)
            .is_some_and(|row| row.source == RelaySource::User)
    }
}
