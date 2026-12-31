//! Local contact identity and contact-list value semantics.

use serde::{Deserialize, Serialize};

use super::{
    connection::ContactConnectionState,
    identity::{AccountId, PeerId},
};

/// A signed grant can always be withdrawn, including during a handshake.
/// Device-only contacts retain their existing connection-check guard.
pub(crate) fn removal_allowed(account: Option<AccountId>, state: ContactConnectionState) -> bool {
    account.is_some() || state != ContactConnectionState::Connecting
}

/// A local chat permission for an authenticated Iroh endpoint.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Contact {
    /// Canonical peer identity used for storage and transport authorization.
    peer_id: PeerId,
    /// Only verified local approvals supply account metadata. The v1 device
    /// document must never confer or preserve an account association.
    #[serde(skip)]
    account_id: Option<AccountId>,
}

impl Contact {
    /// Creates a contact addressed by the supplied canonical peer identity.
    ///
    /// The constructor does not perform string parsing. Untrusted text becomes a
    /// [`PeerId`] at the network identity boundary first.
    pub fn new(peer_id: PeerId) -> Self {
        Self {
            peer_id,
            account_id: None,
        }
    }

    pub(crate) fn approved(peer_id: PeerId, account_id: AccountId) -> Self {
        Self {
            peer_id,
            account_id: Some(account_id),
        }
    }

    pub(crate) fn account_id(&self) -> Option<AccountId> {
        self.account_id
    }

    /// Returns the peer identity that addresses this contact.
    pub fn peer_id(&self) -> &PeerId {
        &self.peer_id
    }
}
