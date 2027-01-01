//! An exclusive book mutation issues, approves or reserves work. A detached
//! submission borrows neither the book nor a transaction while awaiting I/O.
//! Dropping it consumes the reservation. Revocation cancels the socket but
//! cannot retract bytes already written. Only the book commits a receipt.

pub(in crate::application) mod review;
#[cfg(test)]
mod tests;

use crate::{
    application::contacts::{ContactBook, WriteFailure},
    domain::{
        account_profile::{Coverage, Kind, MetadataStatus, Outcome, RelayStatus, Renewal, Status},
        nostr::{MAX_RELAYS, NostrPolicy, Relay},
    },
    invitation::VerifiedInvitation,
    network::discovery::{DEADLINE, SubmissionError, evidence::Evidence},
    storage::{
        ProfileLock, StorageProfile, account,
        settings::{NostrSave, SettingsStore},
        sqlite::{
            Role, Snapshot,
            discovery::{Publication, Reservation},
            profiles::metadata::Metadata,
        },
    },
};
use anyhow::{Context, Result, ensure};
use nostr::types::Timestamp;
use std::{future::poll_fn, sync::Arc, task::Poll};
use tokio::sync::watch;

pub(in crate::application) const RENEWAL_WINDOW: u64 = 86_400;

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
                .context("Nostr consent withdrawn. Fresh approval required")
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
        self.submissions.retain(|(_, relay), sender| {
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

    fn cancel_kind(&mut self, kind: Kind) {
        self.publications.send_replace(());
        self.submissions.retain(|(active, _), sender| {
            if *active == kind {
                sender.send_replace(());
            }
            *active != kind
        });
    }

    fn reconcile_publication(&mut self) -> Result<NostrPolicy> {
        let settings = policy(&self.lock, self.profile)?;
        if self.current()?.discovery.has_publication() {
            self.offline(|db, expected| db.restrict_discovery(expected, &settings, &settings))?;
        }
        Ok(settings)
    }

    pub(crate) fn stop_publication(&mut self, kind: Kind) -> Result<()> {
        self.cancel_kind(kind);
        // Only a verified snapshot without this job releases the session hold.
        self.failed_stops.insert(kind);
        self.offline(|db, expected| db.revoke_publication(expected, kind))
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
        let renewal = match event.expires_at().saturating_sub(now.as_secs()) {
            _ if event.revision() > now.as_secs() => Renewal::ClockBehind,
            0 => Renewal::Expired,
            1..=RENEWAL_WINDOW => Renewal::Due,
            _ => Renewal::Current,
        };
        let (coverage, targets) =
            relay_status(job, Timestamp::from_secs(event.revision()), |time| {
                time.as_secs() < event.expires_at()
                    && matches!(renewal, Renewal::Current | Renewal::Due)
                    && !self.failed_stops.contains(&Kind::Roster)
            });
        Ok(Some(Status {
            event_id: event.event_id(),
            expires_at: event.expires_at(),
            renewal,
            coverage,
            targets,
        }))
    }

    pub(in crate::application) fn metadata_status(&self) -> Result<Option<MetadataStatus>> {
        let snapshot = self.current()?;
        let Some(job) = snapshot.discovery.publication(Kind::Metadata) else {
            return Ok(None);
        };
        let profile = Metadata::parse(snapshot.local.account(), job.event_json())?;
        if let Some(name) = profile.display_name() {
            crate::domain::profile::public_name(name.to_owned())?;
        }
        let (coverage, targets) = relay_status(job, profile.created_at(), |_| {
            !self.failed_stops.contains(&Kind::Metadata)
        });
        Ok(Some(MetadataStatus {
            event_id: profile.id().to_hex(),
            display_name: profile.display_name().map(str::to_owned),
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
        let roster = self
            .status_at(now)?
            .into_iter()
            .flat_map(|status| status.targets)
            .map(|row| (Kind::Roster, row));
        let metadata = self
            .metadata_status()?
            .into_iter()
            .flat_map(|status| status.targets)
            .map(|row| (Kind::Metadata, row));
        let due: Vec<_> = roster
            .chain(metadata)
            .filter(|(_, row)| row.due.is_some_and(|time| time <= now))
            .map(|(kind, row)| (kind, row.relay))
            .collect();
        if due.is_empty() {
            return Ok(Vec::new());
        }
        self.offline(|db, expected| db.reserve_round(expected, &due, now))?;
        let mut work = Vec::with_capacity(due.len());
        for (kind, relay) in due {
            let reservation = self
                .current()?
                .discovery
                .publication(kind)
                .expect("committed publication reservation")
                .reservation(&relay)?;
            let (sender, cancel) = watch::channel(());
            self.submissions.insert((kind, relay), sender);
            work.push(Submission {
                reservation,
                lock: self.lock.clone(),
                profile: self.profile,
                cancel,
            });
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
                .get(&(receipt.reservation.kind(), receipt.relay().clone()))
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

fn relay_status(
    job: &Publication,
    created_at: Timestamp,
    eligible: impl Fn(&Timestamp) -> bool,
) -> (Coverage, Vec<RelayStatus>) {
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
                .map(|time| time.max(created_at))
                .filter(&eligible),
        })
        .collect();
    (coverage, targets)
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

enum Dispatch {
    Devices(Box<VerifiedInvitation>),
    Name(Evidence),
}

impl Dispatch {
    fn event(&self) -> &nostr::event::Event {
        match self {
            Self::Devices(roster) => roster.event(),
            Self::Name(profile) => profile.event(),
        }
    }
}

impl Submission {
    pub fn relay(&self) -> &Relay {
        self.reservation.relay()
    }

    async fn eligible(&self, clock: fn() -> Timestamp) -> Result<Dispatch> {
        let reservation = self.reservation.clone();
        let lock = self.lock.clone();
        let profile = self.profile;
        let event = check_owner(lock.clone(), profile, move |identity, snapshot| {
            let job = snapshot
                .discovery
                .publication(reservation.kind())
                .context("publication consent withdrawn")?;
            job.pending(&reservation)?;
            let event = match reservation.kind() {
                Kind::Roster => {
                    let roster = identity
                        .authority
                        .roster()
                        .context("missing owner roster")?;
                    Dispatch::Devices(Box::new(roster.clone()))
                }
                Kind::Metadata => {
                    let profile = Evidence::parse(identity.account_id, job.event_json())?;
                    snapshot
                        .discovery
                        .evidence
                        .check_profile(identity.account_id, &profile)?;
                    Dispatch::Name(profile)
                }
            };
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
        match &event {
            Dispatch::Devices(roster) => roster.check_window(now)?,
            Dispatch::Name(profile) => ensure!(
                profile.event().created_at <= now,
                "clock precedes published profile"
            ),
        }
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
