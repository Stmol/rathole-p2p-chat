//! Application-facing view data shared by the TUI and the session bridge.
//!
//! These types are deliberately free of Iroh, Ratatui, and storage dependencies,
//! so the network layer can publish observations into them without the TUI
//! depending on the runtime. Session diagnostics such as the selected path, the
//! connection start, and recovery counters are runtime-only and never persisted.

use std::{collections::BTreeMap, time::Instant};

use crate::domain::{
    connection::{ContactConnectionState, ContactRecovery, SelectedPath},
    contact::Contact,
    identity::{AccountId, PeerId},
    relay::RelaySource,
};
use crate::network::chat::IrohPathMode;
use crate::protocol::MessageId;

/// Identity of a contact row; the same value addresses messages and transcripts.
pub type ContactId = PeerId;
/// Positional identity of a relay row in the current configuration list.
pub type RelayId = usize;

/// Runtime contact row shown in the sidebar and details panel.
///
/// Path, address, `connected_since`, and recovery values are session diagnostics
/// only. They are never restored from contact storage.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContactView {
    pub peer_id: PeerId,
    /// Present only for endpoints with active verified local approval.
    pub account_id: Option<AccountId>,
    pub unread_count: usize,
    pub connection_state: ContactConnectionState,
    /// Observed selected transport path for the current connected session.
    pub selected_path: SelectedPath,
    /// Monotonic start of the current logical `Connected` session, when active.
    pub connected_since: Option<Instant>,
    /// Outbound dial recovery diagnostics for the current session.
    pub recovery: ContactRecovery,
}

impl ContactView {
    /// Creates a disconnected row with no unread messages and idle recovery.
    pub fn from_peer_id(peer_id: PeerId) -> Self {
        Self {
            peer_id,
            account_id: None,
            unread_count: 0,
            connection_state: ContactConnectionState::NotConnected,
            selected_path: SelectedPath::unknown(),
            connected_since: None,
            recovery: ContactRecovery::idle(),
        }
    }

    /// Returns the identity used to key drafts, transcripts, and sends.
    pub fn id(&self) -> ContactId {
        self.peer_id.clone()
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
    /// Relay URL in the textual form Iroh accepts.
    pub url: String,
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
    /// Local peer identity displayed and shared by the user.
    pub own_peer_id: PeerId,
    /// Public Nostr identity, separate from the endpoint used for chat.
    pub own_account_id: AccountId,
    /// Contact rows in local configuration order.
    pub contacts: Vec<ContactView>,
    /// Relay rows in local configuration order.
    pub relays: Vec<RelayView>,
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
        own_peer_id: PeerId,
        own_account_id: AccountId,
        contacts: Vec<Contact>,
        relays: Vec<RelayView>,
        transport_mode: TransportMode,
    ) -> Self {
        Self {
            own_peer_id,
            own_account_id,
            contacts: contacts
                .into_iter()
                .map(|contact| {
                    let mut view = ContactView::from_peer_id(contact.peer_id().clone());
                    view.account_id = contact.account_id();
                    view.connection_state = ContactConnectionState::Connecting;
                    view
                })
                .collect(),
            relays,
            transport_mode,
            chats: BTreeMap::new(),
        }
    }
}

/// Compact display form for sidebar and chat titles.
pub fn short_peer_id(peer_id: &PeerId) -> String {
    let value = peer_id.as_str();
    let chars: Vec<char> = value.chars().collect();
    if chars.len() < 16 {
        return value.to_owned();
    }
    let first: String = chars.iter().take(8).collect();
    let last: String = chars[chars.len() - 6..].iter().collect();
    format!("{first}…{last}")
}

/// Middle-ellipsis truncation that keeps the value within `max_chars`.
pub fn fit_peer_id(value: &str, max_chars: usize) -> String {
    let chars: Vec<char> = value.chars().collect();
    if chars.len() <= max_chars {
        return value.to_owned();
    }
    if max_chars == 0 {
        return String::new();
    }
    if max_chars == 1 {
        return "…".to_owned();
    }
    let available = max_chars - 1;
    let head = available.div_ceil(2);
    let tail = available / 2;
    let first: String = chars.iter().take(head).collect();
    let last: String = chars[chars.len() - tail..].iter().collect();
    format!("{first}…{last}")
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
    use crate::network::identity::peer_id_from_secret;

    #[test]
    fn short_peer_id_keeps_short_values_and_truncates_long_ones() {
        let short = PeerId::from_canonical("abcdefghijklmno".into());
        assert_eq!(short_peer_id(&short), "abcdefghijklmno");

        let long = peer_id_from_secret(&iroh::SecretKey::from_bytes(&[9; 32]));
        let compact = short_peer_id(&long);
        assert!(compact.contains('…'));
        assert_eq!(compact.chars().count(), 8 + 1 + 6);
    }

    #[test]
    fn fit_peer_id_uses_available_width() {
        let value = "890456a6bd1534a61bc194d54987895b3547f91d3293abca294ce944f06cec88";
        assert_eq!(fit_peer_id(value, value.chars().count()), value);

        let fitted = fit_peer_id(value, 31);
        assert_eq!(fitted.chars().count(), 31);
        assert!(fitted.contains('…'));
        assert!(fitted.starts_with("890456a6bd153"));
        assert!(fitted.ends_with("f06cec88"));
    }

    #[test]
    fn utc_time_label_uses_utc_clock_fields_without_a_timezone_dependency() {
        assert_eq!(utc_time_label(3_661_000), "01:01 UTC");
    }

    #[test]
    fn from_configuration_marks_startup_contacts_as_connecting() {
        let own = peer_id_from_secret(&iroh::SecretKey::from_bytes(&[40; 32]));
        let peer = peer_id_from_secret(&iroh::SecretKey::from_bytes(&[41; 32]));
        let account = crate::tui::tests::account_id();
        let data = TuiData::from_configuration(
            own.clone(),
            account,
            vec![Contact::approved(peer.clone(), account)],
            Vec::new(),
            TransportMode::Saved(IrohPathMode::Auto),
        );

        assert_eq!(data.own_peer_id, own);
        assert_eq!(data.own_account_id, account);
        assert_eq!(data.contacts.len(), 1);
        assert_eq!(data.contacts[0].peer_id, peer);
        assert_eq!(data.contacts[0].account_id, Some(account));
        assert_eq!(
            data.contacts[0].connection_state,
            ContactConnectionState::Connecting
        );
        assert_eq!(
            ContactView::from_peer_id(peer).connection_state,
            ContactConnectionState::NotConnected
        );
    }
}
