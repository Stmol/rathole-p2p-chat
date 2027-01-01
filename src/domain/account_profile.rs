//! Public account presentation and request identities. Only the session owns
//! the matching consumable reviews. No proof, signer or endpoint enters a view.
use super::{
    contact::Alias,
    identity::AccountId,
    nostr::{Relay, RelayHint},
    profile::PublicProfile,
};
use nostr::types::Timestamp;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
#[repr(u16)]
pub(crate) enum Kind {
    Metadata = nostr::event::Kind::Metadata.as_u16(),
    Roster = crate::invitation::KIND.as_u16(),
}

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
    ClockBehind,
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
pub(crate) struct MetadataStatus {
    pub display_name: Option<String>,
    pub event_id: String,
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
pub(crate) const REFRESH_PAUSE: &str = "Settings blocked. Daily checks paused until restart.";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ProfileView {
    pub account: AccountId,
    pub name: Option<Alias>,
    pub role: ProfileRole,
    pub hints: Vec<RelayHint>,
    pub targets: Vec<Relay>,
    pub sources: Vec<Relay>,
    pub publication: Option<Status>,
    pub metadata: Option<MetadataStatus>,
    pub publication_pause: Option<&'static str>,
    pub failed_stops: std::collections::BTreeSet<Kind>,
    pub refresh_relays: Vec<Relay>,
    pub refresh_pause: Option<&'static str>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct PublicationPreview {
    pub npub: String,
    pub choice: PublicationChoice,
    pub devices: Option<DevicePreview>,
    pub metadata: Option<MetadataPreview>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DevicePreview {
    pub active: usize,
    pub withdrawn: usize,
    pub revision: u64,
    pub expires_at: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct MetadataPreview {
    pub name: Option<String>,
    pub display_name: String,
    pub previous_display_name: Option<String>,
    pub incomplete: Vec<Relay>,
    pub preserved: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct PublicationTargets {
    pub relays: Vec<Relay>,
    pub retry: Retry,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct PublicationChoice {
    pub name: Option<(Alias, PublicationTargets)>,
    pub devices: Option<PublicationTargets>,
}

impl PublicationChoice {
    /// Preview and dispatch must disclose the same ordered set of readers.
    pub fn sources(&self, search: &[Relay]) -> Vec<Relay> {
        let Some((_, targets)) = &self.name else {
            return Vec::new();
        };
        search
            .iter()
            .chain(
                targets
                    .relays
                    .iter()
                    .filter(|relay| !search.contains(relay)),
            )
            .cloned()
            .collect()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct RequestId(pub u64);
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ShareId(pub RequestId);
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct PublishId(pub RequestId);
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct RefreshId(pub RequestId);

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum ProfileIntent {
    Save(RequestId, Alias),
    Copy(RequestId),
    ReviewShare(ShareId, Vec<RelayHint>),
    ConfirmShare(ShareId, Vec<RelayHint>),
    ReviewPublication(PublishId, PublicationChoice, Vec<Relay>),
    ConfirmPublication(PublishId, PublicationChoice),
    Stop(RequestId, Kind),
    ReviewRefresh(RefreshId, Vec<Relay>),
    ConfirmRefresh(RefreshId, Vec<Relay>),
    StopRefresh(RequestId),
    HoldReview,
    Cancel,
}
impl ProfileIntent {
    pub fn request_id(&self) -> Option<RequestId> {
        match self {
            Self::Save(id, _) | Self::Copy(id) | Self::Stop(id, _) => Some(*id),
            Self::ReviewShare(id, _) | Self::ConfirmShare(id, _) => Some(id.0),
            Self::ReviewPublication(id, ..) | Self::ConfirmPublication(id, ..) => Some(id.0),
            Self::ReviewRefresh(id, _) | Self::ConfirmRefresh(id, _) => Some(id.0),
            Self::StopRefresh(id) => Some(*id),
            Self::HoldReview | Self::Cancel => None,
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
    RefreshReady(RefreshId, Vec<Relay>),
    RefreshSaved(RefreshId),
    RefreshStopped(RequestId),
    /// Synchronous queue refusal before the session has received HoldReview.
    ReviewUnavailable(&'static str),
    Failed(RequestId, &'static str),
}
