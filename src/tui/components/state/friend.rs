//! A single request survives minimising the search. Dismissal drops both
//! the masked editor and any proposed approval, including the comparison.
use super::TextEditor;
use crate::{
    domain::{
        contact::{ApprovalAction, ApprovalPreview, ContactId, KeyConfirmation, Permission},
        friend::{Candidate, Destinations, FriendId, NameQuery},
        identity::AccountId,
        nostr::{Relay, RelayHint},
    },
    tui::{
        components::form::Viewport,
        model::{ContactView, labels::key_suffixes},
    },
};

pub(crate) struct CandidateRow {
    pub account: AccountId,
    pub label: String,
}

pub(crate) enum ResultContext {
    General,
    NameSearch,
    DeviceListUnavailable,
    Contact(ContactId),
}

pub(crate) enum Page {
    Input(TextEditor),
    Details(ContactId),
    Alias(ContactId, TextEditor, Option<&'static str>),
    Preparing,
    Indexes {
        query: NameQuery,
        choices: Vec<Relay>,
        selected: Vec<Relay>,
    },
    SearchingNames,
    Candidates(Vec<CandidateRow>, Vec<String>),
    PreparingCandidate(AccountId),
    PreparingName(AccountId),
    Destinations(Destinations, Vec<RelayHint>),
    Searching(Destinations),
    Review {
        preview: ApprovalPreview,
        sources: Vec<String>,
        confirmation: Option<KeyConfirmation>,
    },
    Committing,
    Result(ResultContext, String, Vec<String>),
}
impl Page {
    pub fn candidates(rows: Vec<Candidate>, sources: Vec<String>) -> Self {
        assert!(
            !rows.is_empty(),
            "empty search must finish without selection"
        );
        let suffixes = key_suffixes(rows.iter().map(|row| row.account));
        let rows = rows
            .into_iter()
            .map(|Candidate { account, name }| CandidateRow {
                account,
                label: format!("…{} · {}", suffixes[&account], name.as_str()),
            })
            .collect();
        Self::Candidates(rows, sources)
    }

    /// A signed successor accounts for every previous device. Keeping or
    /// losing a grant means the review expected a live row, so disappearance
    /// cannot be treated as a fresh approval of an inactive account.
    pub fn restores_inactive_contact(&self) -> bool {
        let Self::Review { preview, .. } = self else {
            return false;
        };
        matches!(preview.action, ApprovalAction::Update(_))
            && preview.devices.iter().all(|device| {
                matches!(
                    device.permission,
                    Permission::Restore | Permission::Gain | Permission::Withdrawn
                )
            })
    }

    pub fn target(&self) -> Option<ContactId> {
        match self {
            Self::Details(id)
            | Self::Alias(id, ..)
            | Self::Result(ResultContext::Contact(id), ..) => Some(*id),
            Self::Review { preview, .. } => match preview.action {
                ApprovalAction::Add => None,
                ApprovalAction::Link(id)
                | ApprovalAction::Update(id)
                | ApprovalAction::AlreadyAdded(id) => Some(id),
            },
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Control {
    Edit,
    Copy,
    Refresh,
    RefreshName,
    Recheck,
}
impl Control {
    pub fn for_contact(contact: &ContactView) -> Vec<Self> {
        let mut controls = vec![Self::Edit];
        if contact.account_id.is_some() {
            controls.extend([Self::Copy, Self::Refresh]);
            if contact.address.is_some() {
                controls.push(Self::Recheck);
            }
            controls.push(Self::RefreshName);
        }
        controls
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Edit => "Edit alias",
            Self::Copy => "Copy Nostr ID",
            Self::Refresh => "Refresh name and devices",
            Self::RefreshName => "Check name once",
            Self::Recheck => "Recheck address",
        }
    }
}

pub(crate) struct FriendState {
    pub id: FriendId,
    /// A generic failure can arrive after the initiating page closed or
    /// while the user is chatting with another friend.
    request_contact: Option<ContactId>,
    pub page: Page,
    pub selected: usize,
    pub hidden: bool,
    pub viewport: Option<Viewport>,
    pub scroll: Option<usize>,
}
impl std::fmt::Debug for FriendState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FriendState")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}
impl FriendState {
    pub fn new(id: FriendId, page: Page) -> Self {
        Self {
            id,
            request_contact: page.target(),
            page,
            selected: 0,
            hidden: false,
            viewport: None,
            scroll: None,
        }
    }

    pub fn show(&mut self, page: Page) {
        self.request_contact = page.target().or(self.request_contact);
        self.page = page;
        self.selected = 0;
        self.viewport = None;
        self.scroll = None;
    }

    pub fn target(&self) -> Option<ContactId> {
        if matches!(self.page, Page::Result(..)) {
            self.request_contact
        } else {
            self.page.target()
        }
    }

    pub fn editing(&self) -> bool {
        matches!(self.page, Page::Input(_) | Page::Alias(..))
    }
    pub fn committing(&self) -> bool {
        matches!(self.page, Page::Committing)
    }
    pub fn needs_cancel(&self) -> bool {
        matches!(
            self.page,
            Page::Preparing
                | Page::Indexes { .. }
                | Page::SearchingNames
                | Page::Candidates(..)
                | Page::PreparingCandidate(_)
                | Page::PreparingName(_)
                | Page::Destinations(..)
                | Page::Searching(_)
                | Page::Review { .. }
        )
    }
    pub fn searching(&self) -> bool {
        matches!(self.page, Page::Searching(_) | Page::SearchingNames)
    }
    pub fn background_hint(&self) -> &'static str {
        if self.searching() {
            "Searching… f Resume"
        } else {
            "Friend result ready · f Open"
        }
    }
}
