//! Public projections only. The session, never the TUI, owns the matching
//! lookup, verified evidence and consumable approval.
use super::{
    contact::{Alias, ApprovalAction, ApprovalPreview, ContactId, KeyConfirmation},
    identity::AccountId,
    nostr::{Relay, RelayHint},
    profile::{PublicIdFormat, contains_encoded_key, public_name},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) struct FriendId(pub u64);

#[derive(Clone, Eq, PartialEq)]
pub(crate) struct MaskedInput(String);

impl MaskedInput {
    pub fn new(text: String) -> Self {
        Self(text)
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for MaskedInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MaskedInput")
    }
}

/// A checked search term may be displayed in a destination preview, but
/// never emitted through diagnostics, including nested intent and update logs.
#[derive(Clone, Eq, PartialEq)]
pub(crate) struct NameQuery(Alias);

impl NameQuery {
    pub fn parse(text: &str) -> anyhow::Result<Self> {
        anyhow::ensure!(
            !Self::reserved(text) && !contains_encoded_key(text),
            "expected a public name"
        );
        Ok(Self(public_name(text.to_owned())?))
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// Reserve malformed or embedded identifiers even when their checksum
    /// or casing prevents decoding. A failed parse must never send them as text.
    pub fn reserved(text: &str) -> bool {
        let lower = text.to_ascii_lowercase();
        lower.contains(['@', '＠'])
            || [
                "npub", "nprofile", "nostr:", "naddr1", "nevent1", "note1", "nrelay1",
            ]
            .iter()
            .any(|prefix| lower.contains(prefix))
    }
}

impl std::fmt::Debug for NameQuery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NameQuery")
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Candidate {
    pub account: AccountId,
    pub name: Alias,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum LookupMode {
    Direct(PublicIdFormat),
    Address,
    ProfileOnly,
    Candidate,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Address {
    Verified(String),
    Unavailable(String),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RefreshResult {
    Success,
    Empty,
    Failure,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct RefreshStatus {
    pub result: RefreshResult,
    pub next: Option<nostr::types::Timestamp>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Destinations {
    pub mode: LookupMode,
    pub account: Option<AccountId>,
    pub name: Option<String>,
    pub configured: Vec<Relay>,
    pub hints: Vec<RelayHint>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum FriendIntent {
    Preview(FriendId, MaskedInput),
    SearchNames(FriendId, Vec<Relay>),
    SelectCandidate(FriendId, AccountId),
    Refresh(FriendId, ContactId),
    RefreshName(FriendId, ContactId, AccountId),
    Recheck(FriendId, ContactId),
    Search(FriendId, Vec<RelayHint>),
    Confirm(FriendId, ApprovalAction, KeyConfirmation),
    Cancel(FriendId),
    Rename(FriendId, ContactId, Option<Alias>),
    Copy(FriendId, ContactId, AccountId),
}

impl FriendIntent {
    pub fn id(&self) -> FriendId {
        match self {
            Self::Preview(id, _)
            | Self::SearchNames(id, _)
            | Self::SelectCandidate(id, _)
            | Self::Refresh(id, _)
            | Self::RefreshName(id, ..)
            | Self::Recheck(id, _)
            | Self::Search(id, _)
            | Self::Confirm(id, ..)
            | Self::Cancel(id)
            | Self::Rename(id, ..)
            | Self::Copy(id, ..) => *id,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum FriendUpdate {
    NoIndexes(FriendId),
    Indexes(FriendId, NameQuery, Vec<Relay>),
    Candidates(FriendId, Vec<Candidate>, Vec<String>),
    Destinations(FriendId, Destinations),
    Review(FriendId, ApprovalPreview, Vec<String>),
    DeviceListUnavailable(FriendId, String, Vec<String>),
    ContactResult(FriendId, ContactId, String, Vec<String>),
    Finished(FriendId, String, Vec<String>),
    Failed(FriendId, String, Vec<String>),
}

impl FriendUpdate {
    pub fn id(&self) -> FriendId {
        match self {
            Self::Destinations(id, _)
            | Self::NoIndexes(id)
            | Self::Indexes(id, ..)
            | Self::Candidates(id, ..)
            | Self::Review(id, ..)
            | Self::DeviceListUnavailable(id, ..)
            | Self::ContactResult(id, ..)
            | Self::Finished(id, ..)
            | Self::Failed(id, ..) => *id,
        }
    }
}
