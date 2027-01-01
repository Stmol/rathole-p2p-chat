//! Public storage for adopted profiles, independent of credentials and transport.
//!
//! Supply an existing private directory (Unix mode 0700) and a new filename
//! to [Repository::create]. Creation commits schema, version and public identity
//! together. A failed creation can leave a reserved file. Inspect it with
//! [Repository::open], which never initializes an empty or incomplete store.
//! Internal consistency cannot establish freshness against whole-file rollback
//! or prove that the local credentials are still held.
//!
//! Each edit takes an immediate write lock and verifies current decisions
//! before changing them. Invalid proposals roll back. After a commit or
//! rollback error the handle refuses further work. Reopen and inspect the
//! committed decisions before taking action. Never retry automatically.

mod decisions;
pub mod discovery;
pub(crate) mod evidence;
mod ownership;
pub mod profiles;
pub(super) mod schema;
mod snapshot;
#[cfg(test)]
mod tests;
pub(super) mod upgrade;

use std::{collections::BTreeMap, path::Path};

use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, TransactionBehavior};

use super::sync_public_parent;
use crate::{
    domain::contact::{Alias, ContactId, Grant, GrantId, LocalContact},
    domain::identity::{AccountId, PeerId},
    invitation::{MAX_EVENT_BYTES, VerifiedInvitation, canonical_peer, request::Request},
};

fn seconds(time: nostr::types::Timestamp) -> Result<i64> {
    i64::try_from(time.as_secs()).with_context(|| format!("timestamp {time} outside SQLite range"))
}

/// Public proof bytes, without file delimiters. A pending request proves
/// device consent only and cannot accompany contact decisions.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Role {
    Owner(Option<String>),
    Pending(String),
    Linked(String),
}

/// A canonical public pin and endpoint with evidence for their specific role.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocalIdentity {
    account: AccountId,
    peer: PeerId,
    role: Role,
}

impl LocalIdentity {
    pub fn new(account: AccountId, peer: PeerId, role: Role) -> Result<Self> {
        canonical_peer(peer.as_str())?;
        match &role {
            Role::Owner(None) => {}
            Role::Owner(Some(json)) => {
                let roster =
                    VerifiedInvitation::parse(json).context(super::ProfileIssue::OwnerRoster)?;
                ensure!(
                    roster.account() == account && roster.primary() == &peer,
                    anyhow::anyhow!("owner roster does not match local account and primary device")
                        .context(super::ProfileIssue::OwnerRoster)
                );
            }
            Role::Linked(json) => {
                let roster = VerifiedInvitation::parse(json)?;
                ensure!(
                    roster.account() == account && roster.peers()[1..].contains(&peer),
                    "linked roster does not match local account and secondary device"
                );
            }
            Role::Pending(json) => {
                ensure!(
                    json.len() <= MAX_EVENT_BYTES && !json.ends_with('\n'),
                    "invalid stored request length or delimiter"
                );
                Request::read(json.as_bytes(), &peer)?.verify_owner(account)?;
            }
        }
        Ok(Self {
            account,
            peer,
            role,
        })
    }

    pub fn account(&self) -> AccountId {
        self.account
    }
    pub fn peer(&self) -> &PeerId {
        &self.peer
    }
    pub fn role(&self) -> &Role {
        &self.role
    }
}

/// The latest signed decision survives even when every grant was removed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Approval {
    pub(super) event: VerifiedInvitation,
    pub(super) active: Vec<PeerId>,
}

impl Approval {
    pub(crate) fn verified(&self) -> &VerifiedInvitation {
        &self.event
    }
    /// Signed primary, even when its local grant was removed.
    pub(crate) fn primary(&self) -> &PeerId {
        self.event.primary()
    }

    pub fn account(&self) -> AccountId {
        self.event.account()
    }
    pub fn event(&self) -> String {
        self.event.json()
    }
    pub fn revision(&self) -> u64 {
        self.event.revision()
    }
    pub fn revoked(&self) -> &[PeerId] {
        self.event.revoked()
    }
    pub fn active(&self) -> &[PeerId] {
        &self.active
    }
}

/// The historical decisions common to both SQLite schemas and legacy files.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::storage) struct Projection {
    pub local: LocalIdentity,
    pub devices: Vec<PeerId>,
    pub approvals: Vec<Approval>,
}

/// Device-only contacts and signed decisions from one consistent transaction.
/// Active grants follow signed roster order. The other signed members have
/// been locally removed. Neither list includes signed withdrawals.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Snapshot {
    pub local: LocalIdentity,
    /// Local presentation only. Never part of a signed identity proof.
    pub display_name: Option<Alias>,
    pub devices: Vec<PeerId>,
    pub approvals: Vec<Approval>,
    identities: BTreeMap<ContactId, LocalContact>,
    permissions: BTreeMap<PeerId, Grant>,
    counters: (i64, i64),
    pub(crate) discovery: discovery::State,
    pub profiles: profiles::State,
}

impl Snapshot {
    pub(super) fn projection(&self) -> Projection {
        Projection {
            local: self.local.clone(),
            devices: self.devices.clone(),
            approvals: self.approvals.clone(),
        }
    }

    pub fn owner(&self, peer: &PeerId) -> Option<Grant> {
        self.permissions.get(peer).copied()
    }
    pub fn grants(&self) -> impl Iterator<Item = (&PeerId, Grant)> {
        self.permissions.iter().map(|(peer, grant)| (peer, *grant))
    }
    pub fn contact(&self, id: ContactId) -> Option<&LocalContact> {
        self.identities.get(&id)
    }
    pub fn identities(&self) -> impl Iterator<Item = &LocalContact> {
        self.identities.values()
    }

    pub(crate) fn approval(&self, account: AccountId) -> Option<&Approval> {
        self.approvals.iter().find(|row| row.account() == account)
    }
}

/// An edit is always applied against the caller's reviewed snapshot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Edit {
    #[cfg(test)]
    Add(PeerId),
    Remove(GrantId),
    RemoveContact(ContactId),
    Rename(ContactId, Alias),
    ClearAlias(ContactId),
}

/// A separate conversion decision consumes the exact reviewed proof and grant.
pub(crate) struct Conversion {
    expected: Snapshot,
    event: VerifiedInvitation,
    peer: PeerId,
    grant: Grant,
}

/// For reconciliation under the profile lock only. The proposed permissions
/// are not authoritative until a fresh verified read confirms them.
#[derive(thiserror::Error)]
#[error("SQLite commit failed; reopen to verify decisions")]
pub struct UncertainCommit {
    pub proposed: Snapshot,
    #[source]
    pub(crate) source: rusqlite::Error,
}

impl std::fmt::Debug for UncertainCommit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UncertainCommit")
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

/// A single connection. Separate processes serialize edits through SQLite.
pub struct Repository {
    connection: Option<Connection>,
}

enum Access {
    Read,
    Write,
}

impl Repository {
    pub fn create(path: &Path, local: &LocalIdentity) -> Result<Self> {
        Self::import(
            path,
            &Projection {
                local: local.clone(),
                devices: Vec::new(),
                approvals: Vec::new(),
            },
        )
    }

    /// Only a new candidate accepts historical decisions. Expiry never
    /// removes prior grants, and an empty subset retains the signed event.
    pub(super) fn import(path: &Path, source: &Projection) -> Result<Self> {
        let connection = schema::connect(path, schema::Access::Create)
            .with_context(|| format!("could not create SQLite database {path:?}"))?;
        #[cfg(test)]
        super::migration::checkpoint("candidate-open")?;
        let mut repository = Self {
            connection: Some(connection),
        };
        repository
            .transaction(Access::Write, |db| {
                schema::install(db, &source.local)?;
                #[cfg(test)]
                super::migration::checkpoint("candidate-schema")?;
                snapshot::populate(db, source)
            })
            .with_context(|| format!("could not initialize SQLite database {path:?}"))?;
        sync_public_parent(path).context("SQLite committed but directory sync failed")?;
        Ok(repository)
    }

    pub fn open(path: &Path) -> Result<Self> {
        let connection = schema::connect(path, schema::Access::Existing)
            .with_context(|| format!("could not open SQLite database {path:?}"))?;
        Self::verified_connection(connection)
            .with_context(|| format!("could not verify SQLite database {path:?}"))
    }

    fn verified_connection(connection: Connection) -> Result<Self> {
        let mut repository = Self {
            connection: Some(connection),
        };
        repository.load()?;
        Ok(repository)
    }

    pub fn load(&mut self) -> Result<Snapshot> {
        self.transaction(Access::Read, snapshot::read)
            .context("could not load SQLite decisions")
    }

    fn edit(
        &mut self,
        change: impl FnOnce(&Connection, &Snapshot) -> Result<()>,
    ) -> Result<Snapshot> {
        self.transaction(Access::Write, |db| {
            let current = snapshot::read(db)?;
            change(db, &current)?;
            snapshot::read(db)
        })
    }

    fn transaction(
        &mut self,
        access: Access,
        operation: impl FnOnce(&Connection) -> Result<Snapshot>,
    ) -> Result<Snapshot> {
        let connection = self
            .connection
            .as_mut()
            .context("reopen SQLite after uncertain transaction")?;
        let transaction = connection
            .transaction_with_behavior(match access {
                Access::Read => TransactionBehavior::Deferred,
                Access::Write => TransactionBehavior::Immediate,
            })
            .context("could not begin SQLite transaction")?;
        match operation(&transaction) {
            Ok(value) => {
                if let Err(error) = transaction.commit() {
                    self.connection = None;
                    // A read can observe another writer's decisions. Only a
                    // write can supply a proposal for commit reconciliation.
                    if matches!(access, Access::Read) {
                        return Err(error).context("could not finish SQLite read transaction");
                    }
                    return Err(UncertainCommit {
                        proposed: value,
                        source: error,
                    }
                    .into());
                }
                Ok(value)
            }
            Err(error) => {
                if let Err(rollback) = transaction.finish() {
                    self.connection = None;
                    return Err(error).context(format!(
                        "SQLite rollback failed ({rollback}); reopen to verify decisions"
                    ));
                }
                Err(error)
            }
        }
    }
}
