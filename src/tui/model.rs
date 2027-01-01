//! Application-facing view data shared by the TUI and the session bridge.
//!
//! These types are deliberately free of Iroh, Ratatui, and storage dependencies,
//! so the network layer can publish observations into them without the TUI
//! depending on the runtime. Session diagnostics such as the selected path, the
//! connection start, and recovery counters are runtime-only and never persisted.

use std::{collections::BTreeMap, time::Instant};

pub(super) mod labels;

use crate::domain::{
    account_profile::{ProfileRole, ProfileView},
    connection::{ContactConnectionState, ContactRecovery, SelectedPath},
    contact::{Alias, ContactId, Grant, contact_label},
    friend::{Address, RefreshResult, RefreshStatus},
    identity::AccountId,
    nostr::NostrPolicy,
    relay::{RelaySource, SettingsRevision},
};
use crate::network::chat::IrohPathMode;
use crate::protocol::MessageId;

/// Positional identity of a relay row in the current configuration list.
pub type RelayId = usize;

/// Public diagnostics for a single active permission, never a send target.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeviceView {
    pub grant: Grant,
    pub(crate) role: Option<ProfileRole>,
    pub connection_state: ContactConnectionState,
    /// Observed selected transport path for the current connected session.
    pub selected_path: SelectedPath,
    /// Monotonic start of the current logical `Connected` session, when active.
    pub connected_since: Option<Instant>,
    /// Outbound dial recovery diagnostics for the current session.
    pub recovery: ContactRecovery,
}

impl DeviceView {
    /// The local grant number stays stable across display reordering.
    pub fn label(&self) -> String {
        let role = match self.role {
            Some(ProfileRole::Primary) => "Primary",
            Some(ProfileRole::Linked) => "Linked",
            None => "Independent",
        };
        format!("{role} #{}", self.grant.id.get())
    }
}

/// The application supplies a committed projection. The TUI owns unread counts.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContactView {
    id: ContactId,
    label: String,
    key_suffix: Option<String>,
    pub alias: Option<Alias>,
    pub public_name: Option<Alias>,
    pub(crate) refresh: Option<RefreshStatus>,
    pub address: Option<Address>,
    pub account_id: Option<AccountId>,
    pub devices: Vec<DeviceView>,
    pub approval_required: bool,
    pub unread_count: usize,
}

impl ContactView {
    pub(crate) fn new(
        id: ContactId,
        alias: Option<Alias>,
        account_id: Option<AccountId>,
        devices: Vec<DeviceView>,
        approval_required: bool,
    ) -> Self {
        assert!(
            devices.iter().all(|device| device.grant.contact == id
                && device.role.is_some() == account_id.is_some())
        );
        Self {
            id,
            label: contact_label(id, alias.as_ref(), account_id),
            key_suffix: None,
            alias,
            public_name: None,
            refresh: None,
            address: None,
            account_id,
            devices,
            approval_required,
            unread_count: 0,
        }
    }

    pub(crate) fn with_profile(
        mut self,
        public_name: Option<Alias>,
        address: Option<Address>,
    ) -> Self {
        assert!(self.account_id.is_some() || (public_name.is_none() && address.is_none()));
        self.public_name = public_name;
        self.address = address;
        self
    }

    pub fn id(&self) -> ContactId {
        self.id
    }

    pub fn connection_state(&self) -> ContactConnectionState {
        use ContactConnectionState::*;
        let mut state = NotConnected;
        for device in &self.devices {
            match device.connection_state {
                Connected => return Connected,
                Connecting => state = Connecting,
                NotConnected => {}
            }
        }
        state
    }

    pub fn label(&self) -> &str {
        match (&self.alias, &self.public_name, &self.address) {
            (None, Some(name), _) => name.as_str(),
            (None, None, Some(Address::Verified(name))) => name,
            _ => &self.label,
        }
    }

    pub fn address_status(&self) -> String {
        match &self.address {
            Some(Address::Verified(name)) => format!("Verified · {name}"),
            Some(Address::Unavailable(name)) => format!("Verification unavailable · {name}"),
            None => "No address linked".into(),
        }
    }

    pub(crate) fn name_check_status(&self) -> Option<&'static str> {
        let cached = self.public_name.is_some();
        Some(match (self.refresh?.result, cached) {
            (RefreshResult::Success, true) => "Profile confirmed",
            (RefreshResult::Success, false) => "Profile confirmed without a name",
            (RefreshResult::Empty, true) => "No profile found · cached name stale",
            (RefreshResult::Empty, false) => "No profile found",
            (RefreshResult::Failure, true) => "Check failed · cached name stale",
            (RefreshResult::Failure, false) => "Check failed",
        })
    }
}

/// Runtime relay row shown in the sidebar and details panel.
///
/// The row reports local configuration only: `enabled` is the local policy flag,
/// not an observation that the relay is reachable.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RelayView {
    /// Position in the configuration list, used for sidebar selection.
    pub id: RelayId,
    /// Origin only. Routed paths never enter the displayed configuration.
    pub origin: String,
    /// Whether the relay came from the shipped set or from the local user.
    pub source: RelaySource,
    /// Eligibility as this device's home relay, independent of peers' choices.
    pub enabled: bool,
}

/// A launch override stays in effect even if the user picks the saved mode again.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TransportMode {
    Saved(IrohPathMode),
    Temporary {
        active: IrohPathMode,
        saved: IrohPathMode,
    },
    /// Only the live endpoint is known. A restart is required to trust the file again.
    Blocked(IrohPathMode),
}

impl TransportMode {
    pub(crate) fn active(self) -> IrohPathMode {
        match self {
            Self::Saved(mode) | Self::Temporary { active: mode, .. } | Self::Blocked(mode) => mode,
        }
    }
}

/// Origin of one transcript row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[allow(dead_code)]
pub enum MessageSender {
    /// Message composed and queued by this process.
    Local,
    /// Message accepted from a remote contact.
    Contact,
}

/// Terminal or in-flight outcome of a locally sent message.
///
/// `Delivered` means the remote runtime accepted the message; it is not a read
/// receipt, and no state here implies durable storage.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeliveryState {
    /// Admitted locally and awaiting a transport outcome.
    Pending,
    /// Remote runtime accepted the message.
    Delivered,
    /// Remote runtime rejected the message with a protocol code.
    Rejected,
    UnknownContact,
    /// No valid receipt. The peer may have received this message.
    Unconfirmed,
    /// The exchange could not start.
    Failed,
}

impl DeliveryState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Delivered => "delivered",
            Self::Rejected => "rejected",
            Self::UnknownContact => "unknown_contact",
            Self::Unconfirmed => "unconfirmed",
            Self::Failed => "failed",
        }
    }
}

/// One row of an in-memory transcript.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MessageView {
    /// Protocol identifier used to match settlements and rejections.
    pub message_id: MessageId,
    /// Whether the row was sent locally or received from the contact.
    pub sender: MessageSender,
    /// Display timestamp rendered from the sender's Unix-millisecond value.
    pub timestamp: String,
    /// Message body held only in this process's memory.
    pub body: String,
    /// Delivery state of a local row; remote rows leave this `None`.
    pub delivery: Option<DeliveryState>,
}

/// Complete application-facing snapshot rendered by one TUI frame.
///
/// Transcripts are online-only and in-memory: `TuiData` is rebuilt at startup
/// and never restored from storage.
#[derive(Clone, Debug)]
pub struct TuiData {
    /// Public Nostr identity, separate from the endpoint used for chat.
    pub profile: ProfileView,
    /// Contact rows in local configuration order.
    pub contacts: Vec<ContactView>,
    /// Relay rows in local configuration order.
    pub relays: Vec<RelayView>,
    pub(crate) nostr: NostrPolicy,
    pub(crate) settings_revision: SettingsRevision,
    /// Transport mode currently applied to the live endpoint.
    ///
    /// Displayed and used to build the transport menu. It is deliberately not a
    /// local expectation: the application layer only reports a mode once the
    /// endpoint has actually been rebuilt with it.
    pub transport_mode: TransportMode,
    pub chats: BTreeMap<ContactId, Vec<MessageView>>,
}

impl TuiData {
    /// Builds the complete runtime view for one application start.
    ///
    /// Contacts and relays come from local configuration; the transport mode
    /// comes from the configuration the endpoint was actually bound with. Every
    /// session diagnostic starts empty because none of it is persisted.
    pub fn from_configuration(
        profile: ProfileView,
        contacts: Vec<ContactView>,
        relays: Vec<RelayView>,
        transport_mode: TransportMode,
        nostr: NostrPolicy,
    ) -> Self {
        Self {
            profile,
            contacts,
            relays,
            nostr,
            settings_revision: SettingsRevision::default(),
            transport_mode,
            chats: BTreeMap::new(),
        }
    }
}

/// Formats a Unix-millisecond timestamp as a UTC `HH:MM:SS` label.
pub fn utc_time_label(unix_ms: i64) -> String {
    let seconds = unix_ms.div_euclid(1_000);
    let hours = seconds.div_euclid(3_600).rem_euclid(24);
    let minutes = seconds.div_euclid(60).rem_euclid(60);
    format!("{hours:02}:{minutes:02} UTC")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_time_label_uses_utc_clock_fields_without_a_timezone_dependency() {
        assert_eq!(utc_time_label(3_661_000), "01:01 UTC");
    }

    #[test]
    fn from_configuration_preserves_the_grouped_projection() {
        let contact = crate::tui::tests::contact(41);
        let account = crate::tui::tests::account_id();
        let data = TuiData::from_configuration(
            crate::tui::tests::profile(),
            vec![contact.clone()],
            Vec::new(),
            TransportMode::Saved(IrohPathMode::Auto),
            crate::domain::nostr::NostrPolicy::shipped(),
        );

        assert_eq!(data.profile.account, account);
        assert_eq!(data.contacts, vec![contact]);
    }
}
