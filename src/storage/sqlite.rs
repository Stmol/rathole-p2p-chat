//! Public storage for adopted profiles, independent of discovery and credentials.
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
pub(super) mod schema;
mod snapshot;
#[cfg(test)]
mod tests;

use std::path::Path;

use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, TransactionBehavior};

use super::sync_public_parent;
use crate::{
    domain::identity::{AccountId, PeerId},
    invitation::{MAX_EVENT_BYTES, VerifiedInvitation, canonical_peer, request::Request},
};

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
                let roster = VerifiedInvitation::parse(json)?;
                ensure!(
                    roster.account() == account && roster.primary() == &peer,
                    "owner roster does not match local account and primary device"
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

/// Device-only contacts and signed decisions from one consistent transaction.
/// Active grants follow signed roster order. The other signed members have
/// been locally removed. Neither list includes signed withdrawals.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Snapshot {
    pub local: LocalIdentity,
    pub devices: Vec<PeerId>,
    pub approvals: Vec<Approval>,
}

impl Snapshot {
    fn approval(&self, account: AccountId) -> Option<&Approval> {
        self.approvals.iter().find(|row| row.account() == account)
    }
}

/// A single connection. Separate processes serialize edits through SQLite.
pub struct Repository {
    connection: Option<Connection>,
}

impl Repository {
    pub fn create(path: &Path, local: &LocalIdentity) -> Result<Self> {
        Self::import(
            path,
            &Snapshot {
                local: local.clone(),
                devices: Vec::new(),
                approvals: Vec::new(),
            },
        )
    }

    /// Only a new candidate accepts historical decisions. Expiry never
    /// removes prior grants, and an empty subset retains the signed event.
    pub(super) fn import(path: &Path, source: &Snapshot) -> Result<Self> {
        let connection = schema::connect(path, schema::Access::Create)
            .with_context(|| format!("could not create SQLite database {path:?}"))?;
        let mut repository = Self {
            connection: Some(connection),
        };
        repository
            .transaction(TransactionBehavior::Immediate, |db| {
                schema::install(db, &source.local)?;
                for peer in &source.devices {
                    decisions::insert_device(db, peer)?;
                }
                for row in &source.approvals {
                    decisions::save_approval(db, &row.event, &row.active)?;
                }
                ensure!(
                    snapshot::read(db)? == *source,
                    "initial SQLite decisions differ from source"
                );
                Ok(())
            })
            .with_context(|| format!("could not initialize SQLite database {path:?}"))?;
        sync_public_parent(path).context("SQLite committed but directory sync failed")?;
        Ok(repository)
    }

    pub fn open(path: &Path) -> Result<Self> {
        let connection = schema::connect(path, schema::Access::Existing)
            .with_context(|| format!("could not open SQLite database {path:?}"))?;
        let mut repository = Self {
            connection: Some(connection),
        };
        repository
            .load()
            .with_context(|| format!("could not verify SQLite database {path:?}"))?;
        Ok(repository)
    }

    pub fn load(&mut self) -> Result<Snapshot> {
        self.transaction(TransactionBehavior::Deferred, snapshot::read)
            .context("could not load SQLite decisions")
    }

    fn edit(
        &mut self,
        change: impl FnOnce(&Connection, &Snapshot) -> Result<()>,
    ) -> Result<Snapshot> {
        self.transaction(TransactionBehavior::Immediate, |db| {
            let current = snapshot::read(db)?;
            change(db, &current)?;
            snapshot::read(db)
        })
    }

    fn transaction<T>(
        &mut self,
        behavior: TransactionBehavior,
        operation: impl FnOnce(&Connection) -> Result<T>,
    ) -> Result<T> {
        let connection = self
            .connection
            .as_mut()
            .context("reopen SQLite after uncertain transaction")?;
        let transaction = connection
            .transaction_with_behavior(behavior)
            .context("could not begin SQLite transaction")?;
        match operation(&transaction) {
            Ok(value) => {
                if let Err(error) = transaction.commit() {
                    self.connection = None;
                    return Err(error).context("SQLite commit failed; reopen to verify decisions");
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
