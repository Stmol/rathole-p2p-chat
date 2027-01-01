//! Publication edits apply to the reviewed snapshot only. A replacement
//! advances its generation even when the owner approves identical bytes.
//! A settings restriction can disable destinations across both kinds but
//! cannot restore a previous approval or create work.

use super::{
    Approved, KINDS, Kind, MAX_RELAYS, Outcome, Publication, Relay, Repository, Reservation,
    Snapshot, Target, invalidate,
};
use crate::{
    domain::{
        account_profile::{PublicationTargets, Retry},
        nostr::NostrPolicy,
    },
    invitation::VerifiedInvitation,
    storage::sqlite::profiles::{CachedProfile, metadata::Metadata},
};
use anyhow::{Context, Result, ensure};
use nostr::types::Timestamp;

impl Repository {
    /// Save a single reviewed selection atomically, including the owner's
    /// latest signed metadata so stopping retries never loses that history.
    pub(crate) fn approve_review(
        &mut self,
        expected: &Snapshot,
        roster: Option<(&VerifiedInvitation, &PublicationTargets)>,
        metadata: Option<(&Metadata, &PublicationTargets)>,
        now: Timestamp,
    ) -> Result<Snapshot> {
        self.edit(|db, current| {
            ensure!(
                current == expected,
                "profile changed since publication review"
            );
            ensure!(
                roster.is_some() || metadata.is_some(),
                "empty publication review"
            );
            if let Some((roster, targets)) = roster {
                Approved::verify(current, Kind::Roster, &roster.json())?.save(
                    db,
                    current,
                    &targets.relays,
                    targets.retry == Retry::RetryTransient,
                    now,
                )?;
            }
            if let Some((profile, targets)) = metadata {
                Approved::verify(current, Kind::Metadata, profile.json())?.save(
                    db,
                    current,
                    &targets.relays,
                    targets.retry == Retry::RetryTransient,
                    now,
                )?;
                CachedProfile::new(profile.clone(), now)?.save(db, current)?;
            }
            Ok(())
        })
    }

    // Storage tests exercise the independent slots without the application cache.
    #[cfg(test)]
    pub(crate) fn approve_publication(
        &mut self,
        expected: &Snapshot,
        kind: Kind,
        json: &str,
        relays: &[Relay],
        retry: bool,
        now: Timestamp,
    ) -> Result<Snapshot> {
        self.edit(|db, current| {
            ensure!(
                current == expected,
                "profile changed since publication review"
            );
            Approved::verify(current, kind, json)?.save(db, current, relays, retry, now)
        })
    }
}

impl Approved<'_> {
    fn save(
        self,
        db: &rusqlite::Connection,
        current: &Snapshot,
        relays: &[Relay],
        retry: bool,
        now: Timestamp,
    ) -> Result<()> {
        self.check_time(now)?;
        ensure!(
            (1..=MAX_RELAYS).contains(&relays.len()),
            "invalid publication target count"
        );
        relays.iter().try_for_each(Relay::ensure_persistable)?;
        let mut targets: Vec<_> = relays
            .iter()
            .map(|relay| Target {
                relay: relay.clone(),
                enabled: true,
                outcome: Outcome::Queued,
                attempt: 0,
                started: None,
                failed: None,
            })
            .collect();
        targets.sort_unstable_by(|a, b| a.relay.as_str().cmp(b.relay.as_str()));
        ensure!(
            targets
                .windows(2)
                .all(|pair| pair[0].relay != pair[1].relay),
            "duplicate publication relay"
        );
        let generation = current
            .discovery
            .slot(self.kind)
            .generation
            .checked_add(1)
            .context("publication generation exhausted")?;
        invalidate(db, self.kind)?;
        Publication {
            scope: self.scope(generation, retry, &targets)?,
            event: self.json.into(),
            retry,
            targets,
        }
        .save(db)
    }
}

impl Repository {
    pub(crate) fn revoke_publication(
        &mut self,
        expected: &Snapshot,
        kind: Kind,
    ) -> Result<Snapshot> {
        self.edit(|db, current| {
            ensure!(current == expected, "publication changed before opt-out");
            invalidate(db, kind)
        })
    }

    pub(crate) fn restrict_discovery(
        &mut self,
        expected: &Snapshot,
        previous: &NostrPolicy,
        next: &NostrPolicy,
    ) -> Result<Snapshot> {
        self.edit(|db, current| {
            ensure!(
                current == expected,
                "profile changed before consent restriction"
            );
            let approved = current.profiles.refresh_relays();
            if !approved.is_empty() {
                let before = previous.search();
                let after = next.search();
                let retained: Vec<_> = approved
                    .iter()
                    .filter(|relay| {
                        before.relays().contains(relay) && after.relays().contains(relay)
                    })
                    .cloned()
                    .collect();
                if retained.len() != approved.len() {
                    crate::storage::sqlite::profiles::refresh::replace_consent(db, &retained)?;
                }
            }
            for publication in KINDS
                .into_iter()
                .filter_map(|kind| current.discovery.publication(kind))
            {
                for target in &publication.targets {
                    if target.enabled
                        && (!previous.can_publish(&target.relay)
                            || !next.can_publish(&target.relay))
                    {
                        Target {
                            enabled: false,
                            ..target.clone()
                        }
                        .save(db, publication.scope)?;
                    }
                }
            }
            Ok(())
        })
    }

    /// Validate one snapshot pair for the entire round. No socket can start
    /// until all reservations have committed together.
    pub(crate) fn reserve_round(
        &mut self,
        expected: &Snapshot,
        due: &[(Kind, Relay)],
        now: Timestamp,
    ) -> Result<Snapshot> {
        ensure!(
            (1..=KINDS.len() * MAX_RELAYS).contains(&due.len()),
            "invalid publication round size {}",
            due.len()
        );
        self.edit(|db, current| {
            ensure!(
                current == expected,
                "publication changed before reservation"
            );
            for (index, (kind, relay)) in due.iter().enumerate() {
                ensure!(
                    !due[..index].contains(&due[index]),
                    "duplicate reservation at index {index}"
                );
                let job = current
                    .discovery
                    .publication(*kind)
                    .context("missing publication consent")?;
                let target = job
                    .targets
                    .iter()
                    .find(|t| t.relay == *relay)
                    .context("unapproved relay")?;
                ensure!(
                    target.due(job.retry).is_some_and(|due| due <= now),
                    "no eligible publication attempt"
                );
                Target {
                    attempt: target.attempt + 1,
                    started: Some(now),
                    outcome: Outcome::Interrupted,
                    failed: None,
                    ..target.clone()
                }
                .save(db, job.scope)?;
            }
            Ok(())
        })
    }

    pub(crate) fn finish_attempt(
        &mut self,
        expected: &Snapshot,
        reservation: &Reservation,
        outcome: Outcome,
        now: Timestamp,
    ) -> Result<Snapshot> {
        self.edit(|db, current| {
            ensure!(
                current == expected,
                "profile changed before publication outcome"
            );
            current
                .discovery
                .publication(reservation.scope.kind)
                .context("publication cancelled")?
                .pending(reservation)?;
            let failed = match outcome {
                Outcome::Accepted | Outcome::Failed => None,
                Outcome::Unconfirmed => Some(now.max(reservation.started)),
                Outcome::Queued | Outcome::Interrupted => {
                    anyhow::bail!("incomplete publication outcome")
                }
            };
            Target {
                relay: reservation.relay.clone(),
                enabled: true,
                attempt: reservation.attempt,
                started: Some(reservation.started),
                failed,
                outcome,
            }
            .save(db, reservation.scope)
        })
    }
}
