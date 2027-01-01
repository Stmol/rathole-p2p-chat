//! Local contact decisions share the exclusive profile guard with chat.
//! Offline review borrows the book exclusively until confirmation or cancellation.
//! A review never grants authority by itself and cannot be reused or redirected.

use crate::{
    domain::{
        account_profile::Kind,
        contact::{Alias, ContactId, Grant, LocalContact},
        identity::{AccountId, PeerId},
        nostr::Relay,
    },
    invitation::VerifiedInvitation,
    storage::{
        ProfileLock, StorageProfile, account,
        sqlite::{Conversion, Edit, Repository, Snapshot, UncertainCommit},
    },
};
use anyhow::{Context, Result};
use nostr::types::Timestamp;
use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

#[cfg(test)]
mod tests;

pub struct ContactBook {
    pub(super) profile: StorageProfile,
    pub(super) lock: Arc<ProfileLock>,
    pub(super) publications: tokio::sync::watch::Sender<()>,
    pub(super) failed_stops: std::collections::BTreeSet<Kind>,
    pub(super) submissions: BTreeMap<(Kind, Relay), tokio::sync::watch::Sender<()>>,
    pub(super) lookup: tokio::sync::watch::Sender<()>,
    pub(super) unsafe_profiles: HashMap<AccountId, Timestamp>,
    snapshot: Option<Snapshot>,
}

const REOPEN: &str = "Contact permissions unavailable; close and reopen the profile";

#[derive(Debug, thiserror::Error)]
#[error("Unexpected permissions after write error; reopen the profile")]
pub(super) struct UnexpectedPermissions;

#[derive(Debug)]
pub(crate) enum WriteFailure {
    Unchanged(anyhow::Error),
    Stop(anyhow::Error),
}

impl ContactBook {
    /// Open the selected profile offline. A running chat already owns its book.
    pub fn open() -> Result<Self> {
        let (lock, _, profile) = super::exclusive_profile()?;
        Self::open_locked(profile, lock)
    }

    pub(super) fn open_locked(profile: StorageProfile, lock: ProfileLock) -> Result<Self> {
        let (identity, mut database) = account::bootstrap(profile, &lock)?;
        drop(identity);
        // Offline approval and opt-out must remain available when config.toml
        // is damaged. Publication operations reconcile policy before use.
        Ok(Self::new(profile, lock.into(), database.load()?))
    }

    pub(super) fn new(profile: StorageProfile, lock: Arc<ProfileLock>, snapshot: Snapshot) -> Self {
        Self {
            profile,
            lock,
            publications: tokio::sync::watch::Sender::new(()),
            failed_stops: Default::default(),
            submissions: BTreeMap::new(),
            lookup: tokio::sync::watch::Sender::new(()),
            unsafe_profiles: HashMap::new(),
            snapshot: Some(snapshot),
        }
    }

    pub(super) fn current(&self) -> Result<&Snapshot> {
        self.snapshot.as_ref().context(REOPEN)
    }

    pub fn contact(&self, id: ContactId) -> Result<Option<&LocalContact>> {
        Ok(self.current()?.contact(id))
    }

    pub fn owner(&self, peer: &PeerId) -> Result<Option<Grant>> {
        Ok(self.current()?.owner(peer))
    }

    pub fn rename(&mut self, id: ContactId, alias: Alias) -> Result<()> {
        self.offline(|db, expected| db.apply(expected, Edit::Rename(id, alias)))
    }

    pub fn clear_alias(&mut self, id: ContactId) -> Result<()> {
        self.offline(|db, expected| db.apply(expected, Edit::ClearAlias(id)))
    }

    pub fn remove_contact(&mut self, id: ContactId) -> Result<()> {
        self.offline(|db, expected| db.apply(expected, Edit::RemoveContact(id)))
    }

    pub fn review_conversion(
        &mut self,
        expected: AccountId,
        event: &str,
    ) -> Result<ConversionReview<'_>> {
        let now = Timestamp::now();
        let confirmed = VerifiedInvitation::parse(event)?.confirm(expected, now)?;
        let review = Conversion::review(self.current()?.clone(), confirmed, now)?;
        Ok(ConversionReview { book: self, review })
    }

    pub(super) fn offline(
        &mut self,
        operation: impl FnOnce(&mut Repository, &Snapshot) -> Result<Snapshot>,
    ) -> Result<()> {
        match self.write(operation) {
            Ok(None) => Ok(()),
            Ok(Some(error)) => {
                Err(error.context("profile change verified as committed after write failure"))
            }
            Err(WriteFailure::Unchanged(error) | WriteFailure::Stop(error)) => Err(error),
        }
    }

    /// Never infer success from endpoint equality. Regranting the same device
    /// after a withdrawal must invalidate a review of its earlier grant.
    pub(super) fn write(
        &mut self,
        operation: impl FnOnce(&mut Repository, &Snapshot) -> Result<Snapshot>,
    ) -> Result<Option<anyhow::Error>, WriteFailure> {
        let lock = self.lock.clone();
        let _access = lock.database_access();
        // Only a verified outcome may restore access, including after a panic.
        let prior = self
            .snapshot
            .take()
            .context(REOPEN)
            .map_err(WriteFailure::Stop)?;
        let attempt = account::reopen(&self.lock).and_then(|mut db| operation(&mut db, &prior));
        match attempt {
            Ok(committed) => {
                self.install_snapshot(&prior, committed);
                Ok(None)
            }
            Err(error) => {
                let actual = account::reopen(&self.lock)
                    .and_then(|mut db| db.load())
                    .map_err(|verify| {
                        WriteFailure::Stop(verify.context(format!(
                            "Could not verify permissions after write error: {error:#}"
                        )))
                    })?;
                if actual == prior {
                    self.snapshot = Some(prior);
                    return Err(WriteFailure::Unchanged(error));
                }
                if error
                    .downcast_ref::<UncertainCommit>()
                    .is_some_and(|failure| failure.proposed == actual)
                {
                    self.install_snapshot(&prior, actual);
                    return Ok(Some(error));
                }
                Err(WriteFailure::Stop(error.context(UnexpectedPermissions)))
            }
        }
    }

    fn install_snapshot(&mut self, prior: &Snapshot, next: Snapshot) {
        self.failed_stops
            .retain(|kind| next.discovery.publication(*kind).is_some());
        if prior.discovery.evidence.bindings != next.discovery.evidence.bindings {
            self.cancel_lookup();
        }
        self.snapshot = Some(next);
    }
}

#[must_use = "discarding this review cancels conversion"]
pub struct ConversionReview<'a> {
    book: &'a mut ContactBook,
    review: Conversion,
}

impl ConversionReview<'_> {
    pub fn npub(&self) -> String {
        self.review.event().account().npub()
    }
    pub fn event_id(&self) -> String {
        self.review.event().event_id()
    }
    pub fn contact(&self) -> &LocalContact {
        self.review.contact()
    }
    pub fn grant(&self) -> Grant {
        self.review.grant()
    }
    pub fn peer(&self) -> &PeerId {
        self.review.peer()
    }
    /// Primary first, then all active secondaries in signed order.
    pub fn devices(&self) -> &[PeerId] {
        self.review.event().peers()
    }
    pub fn withdrawn(&self) -> &[PeerId] {
        self.review.event().revoked()
    }
    pub fn additional_permissions(&self) -> impl Iterator<Item = &PeerId> {
        self.devices().iter().filter(|peer| *peer != self.peer())
    }

    pub fn confirm(self) -> Result<()> {
        self.confirm_at(Timestamp::now)
    }

    fn confirm_at(self, now: impl Fn() -> Timestamp) -> Result<()> {
        self.book
            .offline(|db, _| db.convert(self.review, None, None, now))
    }
}
