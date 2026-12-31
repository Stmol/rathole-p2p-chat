//! Public account presentation and request identities. Only the session owns
//! the matching consumable reviews. No proof, signer or endpoint enters a view.
use super::{
    contact::Alias,
    identity::AccountId,
    nostr::{Relay, RelayHint},
    profile::PublicProfile,
};
use nostr::types::Timestamp;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Retry {
    Once,
    RetryTransient,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Coverage {
    Complete,
    Partial,
    Unconfirmed,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Renewal {
    Current,
    Due,
    Expired,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Queued,
    Interrupted,
    Unconfirmed,
    Failed,
    Accepted,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Status {
    pub event_id: String,
    pub expires_at: u64,
    pub renewal: Renewal,
    pub coverage: Coverage,
    pub targets: Vec<RelayStatus>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RelayStatus {
    pub relay: Relay,
    pub enabled: bool,
    pub attempts: u8,
    pub outcome: Outcome,
    pub due: Option<Timestamp>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ProfileRole {
    Primary,
    Linked,
}

pub(crate) const SETTINGS_PAUSE: &str =
    "Settings blocked. Publication paused until restart. Check config.toml.";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ProfileView {
    pub account: AccountId,
    pub name: Option<Alias>,
    pub role: ProfileRole,
    pub hints: Vec<RelayHint>,
    pub targets: Vec<Relay>,
    pub publication: Option<Status>,
    pub publication_pause: Option<&'static str>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct PublicationPreview {
    pub npub: String,
    pub active: usize,
    pub withdrawn: usize,
    pub revision: u64,
    pub expires_at: u64,
    pub relays: Vec<Relay>,
    pub retry: Retry,
    pub disclosure: &'static str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct RequestId(pub u64);
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ShareId(pub RequestId);
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct PublishId(pub RequestId);

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum ProfileIntent {
    Save(RequestId, Alias),
    Copy(RequestId),
    ReviewShare(ShareId, Vec<RelayHint>),
    ConfirmShare(ShareId, Vec<RelayHint>),
    ReviewPublication(PublishId, Vec<Relay>, Retry),
    ConfirmPublication(PublishId, Vec<Relay>, Retry),
    Stop(RequestId),
    Cancel,
}
impl ProfileIntent {
    pub fn request_id(&self) -> Option<RequestId> {
        match self {
            Self::Save(id, _) | Self::Copy(id) | Self::Stop(id) => Some(*id),
            Self::ReviewShare(id, _) | Self::ConfirmShare(id, _) => Some(id.0),
            Self::ReviewPublication(id, ..) | Self::ConfirmPublication(id, ..) => Some(id.0),
            Self::Cancel => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum ProfileUpdate {
    Snapshot(ProfileView),
    Saved(RequestId),
    Copied(RequestId),
    Shared(ShareId),
    ShareReady(ShareId, PublicProfile),
    PublicationReady(PublishId, PublicationPreview),
    Approved(PublishId),
    Stopped(RequestId),
    Failed(RequestId, &'static str),
}
