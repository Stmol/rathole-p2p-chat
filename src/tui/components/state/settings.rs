//! Draft URLs never enter Debug, history or the terminal. The review keeps
//! the original settings revision until the user cancels or confirms.
use super::TextEditor;
use crate::{
    domain::{
        nostr::NostrEdit,
        relay::{IrohEdit, SettingsRevision},
    },
    network::chat::IrohPathMode,
    tui::components::form::Viewport,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Network {
    Iroh,
    Nostr,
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
    pub selected: usize,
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
    pub fn new(revision: SettingsRevision, page: Page) -> Self {
        Self {
            revision,
            page,
            selected: 0,
            viewport: None,
            scroll: None,
        }
    }
    pub fn editing(&self) -> bool {
        matches!(self.page, Page::Entry(..))
    }
}
