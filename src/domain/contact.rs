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
}

impl Contact {
    /// Creates a contact addressed by the supplied canonical peer identity.
    ///
    /// The constructor does not perform string parsing. Untrusted text becomes a
    /// [`PeerId`] at the network identity boundary first.
    pub fn new(peer_id: PeerId) -> Self {
        Self { peer_id }
    }

    /// Returns the peer identity that addresses this contact.
    pub fn peer_id(&self) -> &PeerId {
        &self.peer_id
    }
}

/// Profile-local identity, retained through verification and account renewal.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ContactId(i64);

impl ContactId {
    pub fn new(value: i64) -> anyhow::Result<Self> {
        anyhow::ensure!(value > 0, "invalid contact ID {value}");
        Ok(Self(value))
    }
    pub fn get(self) -> i64 {
        self.0
    }
}

/// One continuous permission. Regranting the same endpoint requires a new ID.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct GrantId(i64);

impl GrantId {
    pub fn new(value: i64) -> anyhow::Result<Self> {
        anyhow::ensure!(value > 0, "invalid grant ID {value}");
        Ok(Self(value))
    }
    pub fn get(self) -> i64 {
        self.0
    }
}

/// A local display preference, never an identity or permission.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Alias(String);

impl Alias {
    pub fn new(value: String) -> anyhow::Result<Self> {
        const MAX_BYTES: usize = 128;
        anyhow::ensure!(
            !value.trim().is_empty() && value.len() <= MAX_BYTES,
            "alias must be nonblank and at most {MAX_BYTES} bytes"
        );
        anyhow::ensure!(!value.chars().any(|c| c.is_control() || matches!(c,
            '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        )), "alias contains a control or separator");
        Ok(Self(value))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Grant {
    pub id: GrantId,
    pub contact: ContactId,
}

/// Safe refusal categories. A storage error can contain endpoint IDs or paths.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub(crate) enum ApprovalRefusal {
    #[error("cannot approve the local account or device")]
    Local,
    #[error("device ownership conflicts with existing contacts")]
    Conflict,
    #[error("review is stale; search again")]
    Stale,
    #[error("could not approve contact")]
    Other,
}

impl ApprovalRefusal {
    pub(crate) fn classify(error: &anyhow::Error) -> Self {
        error.downcast_ref::<Self>().copied().unwrap_or(Self::Other)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ApprovalAction {
    Add,
    Link(ContactId),
    Update(ContactId),
    AlreadyAdded(ContactId),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum KeyConfirmation {
    Pinned,
    Compared(AccountId),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Permission {
    Keep,
    Gain,
    Restore,
    Convert,
    Lose,
    Withdrawn,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ReviewedDevice {
    pub label: String,
    pub primary: bool,
    pub permission: Permission,
}

/// Presentation only. The session retains the proof and exact reviewed grants.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ApprovalPreview {
    pub account: AccountId,
    /// NIP-05 proof requires independent key comparison even if the public name matches.
    pub name: Option<String>,
    pub public_name: Option<Alias>,
    pub revision: u64,
    pub expires_at: u64,
    pub action: ApprovalAction,
    pub devices: Vec<ReviewedDevice>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ContactKind {
    Device(PeerId),
    Verified(AccountId),
}

/// A verified contact may have no remaining grants. The label is local
/// presentation and may coincide with any number of other labels.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocalContact {
    pub id: ContactId,
    pub alias: Option<Alias>,
    pub kind: ContactKind,
}

impl LocalContact {
    pub fn label(&self) -> String {
        let account = match self.kind {
            ContactKind::Verified(account) => Some(account),
            ContactKind::Device(_) => None,
        };
        contact_label(self.id, self.alias.as_ref(), account)
    }
}

pub(crate) fn contact_label(
    id: ContactId,
    alias: Option<&Alias>,
    account: Option<AccountId>,
) -> String {
    if let Some(alias) = alias {
        return alias.as_str().to_owned();
    }
    match account {
        None => format!("Contact {}", id.get()),
        Some(account) => account.npub(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn constrained_ids_and_aliases() {
        for value in [i64::MIN, -1, 0] {
            assert!(ContactId::new(value).is_err());
            assert!(GrantId::new(value).is_err());
        }
        let limit = "é".repeat(64);
        assert_eq!(Alias::new(limit.clone()).unwrap().as_str(), limit);
        for invalid in [
            "",
            "  ",
            "x\r",
            "x\u{9b}",
            "\x1b[30m",
            "x\u{2028}",
            "x\u{2029}",
            "x\u{202a}",
            "x\u{2067}",
            "x\u{061c}",
            &format!("{limit}x"),
        ] {
            assert!(Alias::new(invalid.to_owned()).is_err());
        }
    }
}
