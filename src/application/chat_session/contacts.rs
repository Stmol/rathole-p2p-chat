//! A chat edit uses the exact verified decisions from the previous edit.
//! Each attempt owns its connection so failed commits cannot leak a handle
//! into reconciliation. The profile lock spans both opens and transport cleanup.

use std::sync::Arc;

use anyhow::{Result, ensure};

use crate::{
    domain::contact::Contact,
    storage::{ProfileLock, account, sqlite::Snapshot},
};

pub(crate) trait ContactRepository {
    fn replace(&mut self, contacts: &[Contact]) -> Result<()>;
    fn reload(&mut self) -> Result<Vec<Contact>>;
}

pub(crate) struct StoredContacts {
    pub(crate) lock: Arc<ProfileLock>,
    pub(crate) snapshot: Snapshot,
}

impl ContactRepository for StoredContacts {
    fn replace(&mut self, contacts: &[Contact]) -> Result<()> {
        self.snapshot = account::reopen(&self.lock)?.replace(&self.snapshot, contacts)?;
        Ok(())
    }

    fn reload(&mut self) -> Result<Vec<Contact>> {
        let current = account::reopen(&self.lock)?.load()?;
        ensure!(
            current.local == self.snapshot.local
                && current.approvals.iter().map(|row| row.event()).eq(self
                    .snapshot
                    .approvals
                    .iter()
                    .map(|row| row.event())),
            "identity or signed evidence changed during chat"
        );
        self.snapshot = current;
        Ok(self.snapshot.contacts())
    }
}

/// Chat preserves insertion order while the database orders by endpoint.
pub(super) fn equivalent(actual: &[Contact], expected: &[Contact]) -> bool {
    let mut sorted = expected.to_vec();
    sorted.sort_unstable_by(|a, b| a.peer_id().as_str().cmp(b.peer_id().as_str()));
    actual == sorted
}
