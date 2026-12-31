//! An exclusive book mutation issues, approves or reserves work. A detached
//! submission borrows neither the book nor a transaction while awaiting I/O.
//! Dropping it consumes the reservation. Revocation cancels the socket but
//! cannot retract bytes already written. Only the book commits a receipt.

#[cfg(test)]
mod tests;

use crate::{
    application::{contacts::ContactBook, invitations},
    domain::{
        identity::PeerId,
        nostr::{MAX_RELAYS, NostrPolicy, Relay},
    },
    invitation::{Change, VerifiedInvitation},
    network::discovery::SubmissionError,
    storage::{
        ProfileLock, StorageProfile, account,
        sqlite::{
            Role,
            discovery::{Outcome, Reservation},
        },
    },
};
use anyhow::{Context, Result, ensure};
use nostr::types::Timestamp;
use std::{future::poll_fn, sync::Arc, task::Poll};
use tokio::sync::watch;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Retry {
    Once,
    RetryTransient,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Coverage {
    Complete,
    Partial,
    Unconfirmed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Renewal {
    Current,
    Due,
    Expired,
}

#[derive(Debug)]
pub struct Status {
    pub event_id: String,
    pub renewal: Renewal,
    pub coverage: Coverage,
    pub targets: Vec<RelayStatus>,
}

#[derive(Debug)]
pub struct RelayStatus {
    pub relay: Relay,
    pub enabled: bool,
    pub attempts: u8,
    pub outcome: Outcome,
    pub due: Option<Timestamp>,
}

#[must_use = "discarding this review does not grant consent"]
pub struct Review {
    cancelled: watch::Receiver<()>,
    event: VerifiedInvitation,
    relays: Vec<Relay>,
    retry: Retry,
}

fn policy(lock: &ProfileLock, profile: StorageProfile) -> Result<NostrPolicy> {
    Ok(lock.settings(profile)?.inspect()?.1.nostr().clone())
}

fn selected(policy: &NostrPolicy, relays: &[Relay]) -> Result<()> {
    ensure!(
        (1..=MAX_RELAYS).contains(&relays.len()),
        "select between one and {MAX_RELAYS} publication relays"
    );
    for (index, relay) in relays.iter().enumerate() {
        ensure!(
            policy.can_publish(relay) && !relays[..index].contains(relay),
            "publication relay {index} is disabled, unconfigured or duplicated"
        );
    }
    Ok(())
}

impl ContactBook {
    /// Save discovery policy independently of Iroh. Reconcile even a failed
    /// settings write because withdrawing consent precedes file replacement.
    pub fn save_nostr_policy(&mut self, next: NostrPolicy) -> Result<Option<String>> {
        let mut settings = self.lock.settings(self.profile)?.adopt(self.lock.clone())?;
        let current = settings.settings().nostr();
        if current
            .rows()
            .iter()
            .any(|row| row.publish && !next.can_publish(row.relay()))
        {
            self.publications.send_replace(());
        }
        self.submissions.retain(|relay, sender| {
            let keep = current.can_publish(relay) && next.can_publish(relay);
            if !keep {
                sender.send_replace(());
            }
            keep
        });
        if current.search() != next.search() {
            self.cancel_lookup();
        }
        let mut result = None;
        self.offline(|db, expected| {
            ensure!(
                &db.load()? == expected,
                "profile changed before policy edit"
            );
            result = Some(settings.save_nostr(next));
            db.load()
        })?;
        result.expect("policy save executed")
    }

    fn cancel_publications(&mut self) {
        self.publications.send_replace(());
        for (_, sender) in std::mem::take(&mut self.submissions) {
            sender.send_replace(());
        }
    }

    fn reconcile_publication(&mut self) -> Result<NostrPolicy> {
        let settings = policy(&self.lock, self.profile)?;
        if self.current()?.discovery.publication.is_some() {
            self.offline(|db, expected| {
                ensure!(
                    &db.load()? == expected,
                    "profile changed before publication"
                );
                db.restrict_publication(&settings, &settings)
            })?;
        }
        Ok(settings)
    }

    /// Issue locally for review only. A changed roster invalidates consent
    /// even if the owner subsequently discards this review.
    pub fn review_publication(&mut self, relays: Vec<Relay>, retry: Retry) -> Result<Review> {
        self.review_at(relays, retry, Timestamp::now())
    }

    fn review_at(&mut self, relays: Vec<Relay>, retry: Retry, now: Timestamp) -> Result<Review> {
        selected(&self.reconcile_publication()?, &relays)?;
        let (identity, repository) = account::bootstrap(self.profile, &self.lock)?;
        identity.authority.signer()?;
        // A same-second renewal reuses the already signed bytes. Only a
        // newer issuance can supersede pending work before approval.
        if identity
            .authority
            .roster()
            .is_some_and(|prior| prior.revision() < now.as_secs())
        {
            self.cancel_publications();
        } else {
            self.publications.send_replace(());
        }
        let mut issued = None;
        self.offline(|db, expected| {
            ensure!(
                &db.load()? == expected,
                "profile changed before publication review"
            );
            issued = Some(invitations::issue(
                repository,
                identity,
                Change::Renew,
                now,
            )?);
            db.load()
        })?;
        Ok(Review {
            cancelled: self.publications.subscribe(),
            event: issued.expect("successful issuance"),
            relays,
            retry,
        })
    }

    pub fn stop_publication(&mut self) -> Result<()> {
        self.cancel_publications();
        self.offline(|db, expected| db.revoke_publication(expected))
    }

    pub fn publication_status(&mut self) -> Result<Option<Status>> {
        if self.current()?.discovery.publication.is_none() {
            return Ok(None);
        }
        self.reconcile_publication()?;
        self.status_at(Timestamp::now())
    }

    fn status_at(&self, now: Timestamp) -> Result<Option<Status>> {
        let snapshot = self.current()?;
        let Some(job) = &snapshot.discovery.publication else {
            return Ok(None);
        };
        let Role::Owner(Some(proof)) = snapshot.local.role() else {
            unreachable!("publication requires a verified owner proof");
        };
        let event = VerifiedInvitation::parse(proof)?;
        ensure!(
            event.revision() <= now.as_secs(),
            "clock precedes published roster"
        );
        let renewal = match event.expires_at().saturating_sub(now.as_secs()) {
            0 => Renewal::Expired,
            1..=86_400 => Renewal::Due,
            _ => Renewal::Current,
        };
        let accepted = job
            .targets
            .iter()
            .filter(|row| row.outcome == Outcome::Accepted)
            .count();
        let coverage = match accepted {
            0 => Coverage::Unconfirmed,
            count if count == job.targets.len() => Coverage::Complete,
            _ => Coverage::Partial,
        };
        let targets = job
            .targets
            .iter()
            .map(|target| RelayStatus {
                relay: target.relay.clone(),
                enabled: target.enabled,
                attempts: target.attempt,
                outcome: target.outcome,
                due: target
                    .due(job.retry)
                    .map(|time| time.max(Timestamp::from_secs(event.revision())))
                    .filter(|time| {
                        time.as_secs() < event.expires_at() && renewal != Renewal::Expired
                    }),
            })
            .collect();
        Ok(Some(Status {
            event_id: event.event_id(),
            renewal,
            coverage,
            targets,
        }))
    }

    /// Each returned item is single-use. The caller can await these in
    /// parallel and pass each result back separately, including after errors.
    pub fn reserve_publication(&mut self) -> Result<Vec<Submission>> {
        self.reserve_at(Timestamp::now())
    }

    fn reserve_at(&mut self, now: Timestamp) -> Result<Vec<Submission>> {
        self.submissions
            .retain(|_, sender| sender.receiver_count() > 0);
        ensure!(
            self.submissions.is_empty(),
            "publication round already in progress"
        );
        self.reconcile_publication()?;
        let Some(status) = self.status_at(now)? else {
            return Ok(Vec::new());
        };
        let mut work = Vec::new();
        for row in status.targets {
            if row.due.is_some_and(|time| time <= now) {
                self.offline(|db, expected| db.reserve(expected, &row.relay, now))?;
                let reservation = self
                    .current()?
                    .discovery
                    .publication
                    .as_ref()
                    .expect("committed publication reservation")
                    .reservation(&row.relay)?;
                let (sender, cancel) = watch::channel(());
                self.submissions.insert(row.relay, sender);
                work.push(Submission {
                    reservation,
                    lock: self.lock.clone(),
                    profile: self.profile,
                    cancel,
                });
            }
        }
        Ok(work)
    }

    /// A positive matching OK counts only after this write succeeds.
    pub fn record_submission(&mut self, receipt: Receipt) -> Result<()> {
        self.record_at(receipt, Timestamp::now())
    }

    fn record_at(&mut self, receipt: Receipt, now: Timestamp) -> Result<()> {
        ensure!(
            self.submissions
                .get(receipt.relay())
                .is_some_and(|sender| receipt.cancel.same_channel(&sender.subscribe())
                    && !receipt.cancel.borrow().has_changed()),
            "obsolete publication round"
        );
        let outcome = match &receipt.result {
            Ok(()) => Outcome::Accepted,
            Err(error) if error.retryable() => Outcome::Unconfirmed,
            Err(_) => Outcome::Failed,
        };
        self.offline(|db, expected| {
            db.finish_attempt(expected, &receipt.reservation, outcome, now)
        })
        .context("could not durably record publication result, check status before retrying")?;
        receipt.result.map_err(Into::into)
    }
}

impl Review {
    pub fn disclosure(&self) -> &'static str {
        "Publication links your account to all active and withdrawn device IDs. Others may retain copies even after you stop publishing."
    }
    pub fn signed_event(&self) -> String {
        self.event.json()
    }
    pub fn npub(&self) -> String {
        self.event.account().npub()
    }
    pub fn active(&self) -> &[PeerId] {
        self.event.peers()
    }
    pub fn withdrawn(&self) -> &[PeerId] {
        self.event.revoked()
    }
    pub fn relays(&self) -> &[Relay] {
        &self.relays
    }
    pub fn retry(&self) -> Retry {
        self.retry
    }
    pub fn approve(self, book: &mut ContactBook) -> Result<()> {
        self.approve_at(book, Timestamp::now())
    }
    fn approve_at(self, book: &mut ContactBook, now: Timestamp) -> Result<()> {
        ensure!(
            self.cancelled.same_channel(&book.publications.subscribe())
                && !self.cancelled.has_changed()?,
            "obsolete publication review"
        );
        let (identity, _) = account::bootstrap(book.profile, &book.lock)?;
        identity.authority.signer()?;
        drop(identity);
        selected(&policy(&book.lock, book.profile)?, &self.relays)?;
        book.cancel_publications();
        book.offline(|db, expected| {
            db.approve_publication(
                expected,
                &self.event,
                &self.relays,
                self.retry == Retry::RetryTransient,
                now,
            )
        })
    }
}

#[must_use = "discarding work consumes the reserved attempt"]
pub struct Submission {
    reservation: Reservation,
    profile: StorageProfile,
    lock: Arc<ProfileLock>,
    cancel: watch::Receiver<()>,
}

#[must_use = "record this relay outcome with ContactBook::record_submission"]
pub struct Receipt {
    reservation: Reservation,
    cancel: watch::Receiver<()>,
    result: Result<(), SubmissionError>,
}

impl Receipt {
    pub fn relay(&self) -> &Relay {
        &self.reservation.relay
    }
}

impl Submission {
    pub fn relay(&self) -> &Relay {
        &self.reservation.relay
    }

    fn eligible(&self, clock: fn() -> Timestamp) -> Result<VerifiedInvitation> {
        let (identity, mut db) = account::bootstrap(self.profile, &self.lock)?;
        identity.authority.signer()?;
        let event = identity
            .authority
            .roster()
            .context("missing owner roster")?
            .clone();
        drop(identity);
        let snapshot = db.load()?;
        ensure!(
            matches!(snapshot.local.role(), Role::Owner(Some(proof)) if *proof == event.json()),
            "owner event changed while loading publication credentials"
        );
        snapshot
            .discovery
            .publication
            .as_ref()
            .context("publication consent withdrawn")?
            .pending(&self.reservation)?;
        ensure!(
            policy(&self.lock, self.profile)?.can_publish(self.relay()),
            "publication relay disabled"
        );
        let now = clock();
        self.reservation.check_time(now)?;
        event.check_window(now)?;
        Ok(event)
    }

    pub async fn send(self) -> Result<Receipt> {
        self.send_at(Timestamp::now).await
    }

    async fn send_at(self, clock: fn() -> Timestamp) -> Result<Receipt> {
        let mut cancel = self.cancel.clone();
        let result = tokio::select! {
            biased;
            _ = cancel.changed() => anyhow::bail!("publication cancelled"),
            result = self.exchange(clock) => result?,
        };
        Ok(Receipt {
            reservation: self.reservation,
            cancel: self.cancel,
            result,
        })
    }

    async fn exchange(&self, clock: fn() -> Timestamp) -> Result<Result<(), SubmissionError>> {
        self.eligible(clock)?;
        let publisher = match self.relay().connect_publication().await {
            Err(error) => return Ok(Err(error)),
            Ok(publisher) => publisher,
        };
        let event = self.eligible(clock)?;
        let mut send = std::pin::pin!(publisher.send(event.event()));
        // A revocation waits only for the current nonblocking socket poll.
        // Never hold the watch read guard across an await.
        poll_fn(|cx| {
            let guard = self.cancel.borrow();
            if guard.has_changed() {
                return Poll::Ready(Err(anyhow::anyhow!("publication cancelled")));
            }
            send.as_mut().poll(cx).map(Ok)
        })
        .await
    }
}
