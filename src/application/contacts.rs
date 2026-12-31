//! Local contact decisions share the exclusive profile guard with chat.
//! Offline review borrows the book exclusively until confirmation or cancellation.
//! A review never grants authority by itself and cannot be reused or redirected.

use crate::{
    domain::{
        contact::{Alias, ContactId, Grant, LocalContact},
        identity::{AccountId, PeerId},
    },
    invitation::VerifiedInvitation,
    storage::{
        ProfileLock, account,
        sqlite::{Conversion, Edit, Repository, Snapshot, UncertainCommit},
    },
};
use anyhow::{Context, Result};
use nostr::types::Timestamp;
use std::sync::Arc;

#[cfg(test)]
mod tests;

pub struct ContactBook {
    lock: Arc<ProfileLock>,
    snapshot: Option<Snapshot>,
}

const REOPEN: &str = "Contact permissions unavailable; close and reopen the profile";

#[derive(Debug)]
pub(crate) enum WriteFailure {
    Unchanged(anyhow::Error),
    Stop(anyhow::Error),
}

impl ContactBook {
    /// Open the selected profile offline. A running chat already owns its book.
    pub fn open() -> Result<Self> {
        let (lock, mut database, identity) = super::exclusive_identity()?;
        drop(identity);
        Ok(Self::new(lock.into(), database.load()?))
    }

    pub(super) fn new(lock: Arc<ProfileLock>, snapshot: Snapshot) -> Self {
        Self {
            lock,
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
                Err(error.context("contact change verified as committed after write failure"))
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
        // Only a verified outcome may restore access, including after a panic.
        let prior = self
            .snapshot
            .take()
            .context(REOPEN)
            .map_err(WriteFailure::Stop)?;
        let attempt = account::reopen(&self.lock).and_then(|mut db| operation(&mut db, &prior));
        match attempt {
            Ok(committed) => {
                self.snapshot = Some(committed);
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
                    self.snapshot = Some(actual);
                    return Ok(Some(error));
                }
                Err(WriteFailure::Stop(error.context(
                    "Unexpected permissions after write error; reopen the profile",
                )))
            }
        }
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
        self.book.offline(|db, _| db.convert(self.review, now))
    }
}
