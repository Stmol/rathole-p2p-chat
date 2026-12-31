//! An exclusive book mutation issues, approves or reserves work. A detached
//! submission borrows neither the book nor a transaction while awaiting I/O.
//! Dropping it consumes the reservation. Revocation cancels the socket but
//! cannot retract bytes already written. Only the book commits a receipt.

#[cfg(test)]
mod tests;

use crate::{
    application::{
        contacts::{ContactBook, WriteFailure},
        invitations,
    },
    domain::{
        account_profile::{
            Coverage, Outcome, PublicationPreview, RelayStatus, Renewal, Retry, Status,
        },
        identity::PeerId,
        nostr::{MAX_RELAYS, NostrPolicy, Relay},
    },
    invitation::{Change, VerifiedInvitation},
    network::discovery::{DEADLINE, SubmissionError},
    storage::{
        ProfileLock, StorageProfile, account,
        settings::{NostrSave, SettingsStore},
        sqlite::{
            LocalIdentity, Role, Snapshot,
            discovery::{Kind, Reservation},
        },
    },
};
use anyhow::{Context, Result, ensure};
use nostr::types::Timestamp;
use std::{future::poll_fn, sync::Arc, task::Poll};
use tokio::sync::watch;

pub(in crate::application) const RENEWAL_WINDOW: u64 = 86_400;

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
        let saved =
            self.save_session_nostr(&mut settings, next)
                .map_err(|failure| match failure {
                    WriteFailure::Unchanged(error) | WriteFailure::Stop(error) => error,
                })?;
        if saved.withdrawn {
            saved
                .file
                .context("Publication consent withdrawn; fresh approval required")
        } else {
            saved.file
        }
    }

    /// Cancel obsolete work before withdrawal and keep verified decisions even
    /// when the settings directory cannot be updated.
    pub(in crate::application) fn save_session_nostr(
        &mut self,
        settings: &mut SettingsStore,
        next: NostrPolicy,
    ) -> Result<NostrSave, WriteFailure> {
        settings
            .verify_owner(&self.lock)
            .map_err(WriteFailure::Unchanged)?;
        let current = settings.settings().nostr();
        if current.publication_relays().ne(next.publication_relays()) {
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
        let warning = self.write(|db, expected| {
            let (committed, saved) = settings.save_nostr(db, expected, next)?;
            result = Some(saved);
            Ok(committed)
        })?;
        if let Some(error) = warning {
            // A changed snapshot matching the uncertain proposal can only
            // mean a committed restriction. No file write was attempted.
            return Ok(NostrSave {
                withdrawn: true,
                file: Err(
                    error.context("Withdrawal verified after commit failure; settings unchanged")
                ),
            });
        }
        Ok(result.expect("policy save executed"))
    }

    pub(in crate::application) fn cancel_publications(&mut self) {
        self.publications.send_replace(());
        for (_, sender) in std::mem::take(&mut self.submissions) {
            sender.send_replace(());
        }
    }

    fn reconcile_publication(&mut self) -> Result<NostrPolicy> {
        let settings = policy(&self.lock, self.profile)?;
        if self
            .current()?
            .discovery
            .publication(Kind::Roster)
            .is_some()
        {
            self.offline(|db, expected| db.restrict_publication(expected, &settings, &settings))?;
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
        let (identity, _) = account::bootstrap(self.profile, &self.lock)?;
        let (prior, event) = invitations::prepare(identity, Change::Renew, now)?;
        self.commit_review(prior, event, relays, retry, now)
    }

    fn commit_review(
        &mut self,
        prior: LocalIdentity,
        event: VerifiedInvitation,
        relays: Vec<Relay>,
        retry: Retry,
        now: Timestamp,
    ) -> Result<Review> {
        ensure!(
            self.current()?.local == prior,
            "profile changed during publication review"
        );
        event.check_window(now)?;
        let unchanged = matches!(prior.role(), Role::Owner(Some(json)) if *json == event.json());
        if !unchanged {
            self.cancel_publications();
        } else {
            self.publications.send_replace(());
        }
        self.offline(|db, expected| {
            ensure!(
                &db.load()? == expected,
                "profile changed before publication review"
            );
            if !unchanged {
                db.save_roster(&prior, &event)?;
            }
            db.load()
        })?;
        Ok(Review {
            cancelled: self.publications.subscribe(),
            event,
            relays,
            retry,
        })
    }

    pub fn stop_publication(&mut self) -> Result<()> {
        self.cancel_publications();
        self.offline(|db, expected| db.revoke_publication(expected, Kind::Roster))
    }

    pub fn publication_status(&mut self) -> Result<Option<Status>> {
        if self
            .current()?
            .discovery
            .publication(Kind::Roster)
            .is_none()
        {
            return Ok(None);
        }
        self.reconcile_publication()?;
        self.status_at(Timestamp::now())
    }

    pub(in crate::application) fn status_at(&self, now: Timestamp) -> Result<Option<Status>> {
        let snapshot = self.current()?;
        let Some(job) = snapshot.discovery.publication(Kind::Roster) else {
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
            1..=RENEWAL_WINDOW => Renewal::Due,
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
            expires_at: event.expires_at(),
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
                self.offline(|db, expected| db.reserve(expected, Kind::Roster, &row.relay, now))?;
                let reservation = self
                    .current()?
                    .discovery
                    .publication(Kind::Roster)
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
    pub(in crate::application) fn preview(&self) -> PublicationPreview {
        PublicationPreview {
            npub: self.npub(),
            active: self.active().len(),
            withdrawn: self.withdrawn().len(),
            revision: self.event.revision(),
            expires_at: self.event.expires_at(),
            relays: self.relays.clone(),
            retry: self.retry,
            disclosure: self.disclosure(),
        }
    }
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
        let (identity, _) = account::bootstrap(book.profile, &book.lock)?;
        identity.authority.signer()?;
        drop(identity);
        self.commit_approval(book, now)
    }
    fn commit_approval(self, book: &mut ContactBook, now: Timestamp) -> Result<()> {
        ensure!(
            self.cancelled.same_channel(&book.publications.subscribe())
                && !self.cancelled.has_changed()?,
            "obsolete publication review"
        );
        selected(&policy(&book.lock, book.profile)?, &self.relays)?;
        book.cancel_publications();
        book.offline(|db, expected| {
            db.approve_publication(
                expected,
                Kind::Roster,
                &self.event.json(),
                &self.relays,
                self.retry == Retry::RetryTransient,
                now,
            )
        })
    }
}

/// Credential access and signing happen on a blocking thread. Only the
/// session may apply the public result, after rechecking policy and history.
pub(in crate::application) enum OwnerRequest {
    Prepare(Vec<Relay>, Retry),
    Approve(Box<Review>),
}

pub(in crate::application) struct CheckedRequest {
    prior: LocalIdentity,
    decision: Decision,
}

enum Decision {
    Prepared(Box<VerifiedInvitation>, Vec<Relay>, Retry),
    Approved(Box<Review>),
}

impl OwnerRequest {
    pub(in crate::application) fn check(
        self,
        book: &ContactBook,
    ) -> impl Future<Output = Result<CheckedRequest>> + use<> {
        check_owner(
            book.lock.clone(),
            book.profile,
            move |identity, snapshot| {
                let decision = match self {
                    Self::Prepare(relays, retry) => {
                        let (_, event) =
                            invitations::prepare(identity, Change::Renew, Timestamp::now())?;
                        Decision::Prepared(Box::new(event), relays, retry)
                    }
                    Self::Approve(review) => {
                        ensure!(
                            identity
                                .authority
                                .roster()
                                .is_some_and(|current| current.json() == review.event.json()),
                            "owner roster changed"
                        );
                        Decision::Approved(review)
                    }
                };
                Ok(CheckedRequest {
                    prior: snapshot.local,
                    decision,
                })
            },
        )
    }
}

impl CheckedRequest {
    pub(in crate::application) fn commit(self, book: &mut ContactBook) -> Result<Option<Review>> {
        ensure!(
            self.prior == book.current()?.local,
            "owner changed during credential check"
        );
        match self.decision {
            Decision::Prepared(event, relays, retry) => {
                selected(&book.reconcile_publication()?, &relays)?;
                book.commit_review(self.prior, *event, relays, retry, Timestamp::now())
                    .map(Some)
            }
            Decision::Approved(review) => {
                review.commit_approval(book, Timestamp::now())?;
                Ok(None)
            }
        }
    }
}

async fn check_owner<T: Send + 'static>(
    lock: Arc<ProfileLock>,
    profile: StorageProfile,
    operation: impl FnOnce(account::Identity, Snapshot) -> Result<T> + Send + 'static,
) -> Result<T> {
    // Dropping the caller stops lock retries. A keychain call already
    // underway can finish, but no worker may write or open a socket.
    let lifetime = Arc::new(());
    let running = Arc::downgrade(&lifetime);
    let check = tokio::task::spawn_blocking(move || {
        let (identity, snapshot) =
            account::publication_state(profile, &lock, || running.upgrade().is_some())?;
        operation(identity, snapshot)
    });
    tokio::time::timeout(DEADLINE, check)
        .await
        .context("publication credential check timed out")?
        .context("publication worker stopped")?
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
        self.reservation.relay()
    }
}

impl Submission {
    pub fn relay(&self) -> &Relay {
        self.reservation.relay()
    }

    async fn eligible(&self, clock: fn() -> Timestamp) -> Result<VerifiedInvitation> {
        let reservation = self.reservation.clone();
        let lock = self.lock.clone();
        let profile = self.profile;
        let event = check_owner(lock.clone(), profile, move |identity, snapshot| {
            let event = identity
                .authority
                .roster()
                .context("missing owner roster")?
                .clone();
            drop(identity);
            snapshot
                .discovery
                .publication(Kind::Roster)
                .context("publication consent withdrawn")?
                .pending(&reservation)?;
            ensure!(
                policy(&lock, profile)?.can_publish(reservation.relay()),
                "publication relay disabled"
            );
            Ok(event)
        })
        .await?;
        ensure!(!self.cancel.has_changed()?, "publication cancelled");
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
        self.eligible(clock).await?;
        let publisher = match self.relay().connect_publication().await {
            Err(error) => return Ok(Err(error)),
            Ok(publisher) => publisher,
        };
        let event = self.eligible(clock).await?;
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
