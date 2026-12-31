//! Standalone public storage, independent of profile discovery and credentials.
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

mod schema;
mod snapshot;
#[cfg(test)]
mod tests;

use std::path::Path;

use anyhow::{Context, Result, ensure};
use nostr::types::Timestamp;
use rusqlite::{Connection, TransactionBehavior, params};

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
#[derive(Debug, Eq, PartialEq)]
pub struct Approval {
    event: VerifiedInvitation,
    active: Vec<PeerId>,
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
#[derive(Debug, Eq, PartialEq)]
pub struct Snapshot {
    pub local: LocalIdentity,
    pub devices: Vec<PeerId>,
    pub approvals: Vec<Approval>,
}

impl Snapshot {
    fn approval(&self, account: AccountId) -> Option<&Approval> {
        self.approvals.iter().find(|row| row.account() == account)
    }

    fn owner(&self, peer: &PeerId) -> Result<Option<&Approval>> {
        if self.devices.contains(peer) {
            return Ok(None);
        }
        self.approvals
            .iter()
            .find(|row| row.active.contains(peer))
            .map(Some)
            .with_context(|| format!("no active permission for {}", peer.as_str()))
    }
}

/// A single connection. Separate processes serialize edits through SQLite.
pub struct Repository {
    connection: Option<Connection>,
}

impl Repository {
    pub fn create(path: &Path, local: &LocalIdentity) -> Result<Self> {
        let connection = schema::connect(path, schema::Access::Create)
            .with_context(|| format!("could not create SQLite database {path:?}"))?;
        let mut repository = Self {
            connection: Some(connection),
        };
        repository
            .transaction(TransactionBehavior::Immediate, |db| {
                schema::install(db, local)?;
                ensure!(
                    snapshot::read(db)?.local == *local,
                    "initial SQLite identity mismatch"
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

    pub fn add_device(&mut self, peer: &PeerId) -> Result<()> {
        canonical_peer(peer.as_str())?;
        self.edit(|db, _| {
            db.execute("INSERT INTO grants(peer) VALUES (?1)", [peer.as_str()])?;
            Ok(())
        })
        .context("could not add device-only contact")
    }

    /// Withdraw one active permission without deleting signed evidence.
    pub fn remove(&mut self, expected: &Snapshot, peer: &PeerId) -> Result<()> {
        canonical_peer(peer.as_str())?;
        self.edit(|db, current| {
            ensure!(
                current.local == expected.local && current.owner(peer)? == expected.owner(peer)?,
                "permission changed since review for {}",
                peer.as_str()
            );
            ensure!(
                db.execute("DELETE FROM grants WHERE peer = ?1", [peer.as_str()])? == 1,
                "no active permission for {}",
                peer.as_str()
            );
            Ok(())
        })
        .context("could not remove SQLite permission")
    }

    /// Explicitly grant all signed members at the supplied approval time.
    /// The caller must independently confirm the expected account. Historical
    /// evidence is never imported through this operation.
    pub fn approve(
        &mut self,
        expected: &Snapshot,
        account: AccountId,
        event: &str,
        now: Timestamp,
    ) -> Result<()> {
        let invitation = VerifiedInvitation::parse(event)?.confirm(account, now)?;
        self.edit(|db, current| {
            let next = invitation.into_verified(now)?;
            let previous = current.approval(account);
            ensure!(
                current.local == expected.local && previous == expected.approval(account),
                "account decision changed since review"
            );
            if let Some(previous) = previous {
                if previous.event.event_id() == next.event_id() {
                    ensure!(
                        previous.active() == next.peers(),
                        "a newer invitation is required after local removal"
                    );
                    return Ok(());
                }
                next.ensure_successor(&previous.event)?;
            }
            let npub = account.npub();
            db.execute(
                "INSERT INTO approvals(account,event) VALUES (?1,?2)
                ON CONFLICT(account) DO UPDATE SET event = excluded.event",
                params![npub, event],
            )?;
            db.execute("DELETE FROM grants WHERE account = ?1", [&npub])?;
            for peer in next.peers() {
                db.execute(
                    "INSERT INTO grants(peer,account) VALUES (?1,?2)",
                    params![peer.as_str(), npub],
                )?;
            }
            Ok(())
        })
        .context("could not approve SQLite roster")
    }

    fn edit(&mut self, change: impl FnOnce(&Connection, &Snapshot) -> Result<()>) -> Result<()> {
        self.transaction(TransactionBehavior::Immediate, |db| {
            let current = snapshot::read(db)?;
            change(db, &current)?;
            snapshot::read(db)?;
            Ok(())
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
