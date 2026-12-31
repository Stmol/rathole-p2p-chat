//! Publication edits apply to the reviewed snapshot only. A replacement
//! advances its generation even when the owner approves identical bytes.
//! A settings restriction can disable destinations across both kinds but
//! cannot restore a previous approval or create work.

use super::{
    Approved, KINDS, Kind, MAX_RELAYS, Outcome, Publication, Relay, Repository, Reservation,
    Snapshot, Target, invalidate,
};
use crate::domain::nostr::NostrPolicy;
use anyhow::{Context, Result, ensure};
use nostr::types::Timestamp;

impl Repository {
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
            let event = Approved::verify(current, kind, json)?;
            event.check_time(now)?;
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
                .slot(kind)
                .generation
                .checked_add(1)
                .context("publication generation exhausted")?;
            invalidate(db, kind)?;
            Publication {
                scope: event.scope(generation, retry, &targets)?,
                event: json.into(),
                retry,
                targets,
            }
            .save(db)
        })
    }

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

    pub(crate) fn restrict_publication(
        &mut self,
        expected: &Snapshot,
        previous: &NostrPolicy,
        next: &NostrPolicy,
    ) -> Result<Snapshot> {
        self.edit(|db, current| {
            ensure!(
                current == expected,
                "profile changed before publication restriction"
            );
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

    pub(crate) fn reserve(
        &mut self,
        expected: &Snapshot,
        kind: Kind,
        relay: &Relay,
        now: Timestamp,
    ) -> Result<Snapshot> {
        self.edit(|db, current| {
            ensure!(
                current == expected,
                "publication changed before reservation"
            );
            let job = current
                .discovery
                .publication(kind)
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
            .save(db, job.scope)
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
