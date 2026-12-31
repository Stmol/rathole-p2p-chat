//! Discovery decisions live alongside, and never confer, chat permission.
//! The sole publication refers to the verified owner proof in local. Its
//! monotonically allocated generation survives withdrawal of consent.

use super::{Repository, Role, Snapshot, evidence};
use crate::{
    domain::account_profile::Outcome,
    domain::nostr::{MAX_RELAYS, NostrPolicy, Relay},
    invitation::VerifiedInvitation,
};
use anyhow::{Context, Result, ensure};
use nostr::types::Timestamp;
use rusqlite::{Connection, params};
use sha2::{Digest, Sha256};
use std::time::Duration;

pub(super) const TABLES: [(&str, &str); 4] = [
    evidence::TABLES[0],
    evidence::TABLES[1],
    (
        "publication",
        "CREATE TABLE publication (
        id INTEGER PRIMARY KEY CHECK(id=1),
        generation INTEGER NOT NULL CHECK(generation>=0),
        scope BLOB,
        retry INTEGER NOT NULL CHECK(retry IN (0,1))
    ) STRICT, WITHOUT ROWID",
    ),
    (
        "publication_targets",
        "CREATE TABLE publication_targets (
        relay TEXT PRIMARY KEY,
        enabled INTEGER NOT NULL CHECK(enabled IN (0,1)),
        attempt INTEGER NOT NULL,
        started INTEGER,
        failed INTEGER,
        outcome TEXT NOT NULL,
        acknowledgement BLOB,
        checksum BLOB NOT NULL
    ) STRICT, WITHOUT ROWID",
    ),
];

pub(super) fn install(db: &Connection) -> Result<()> {
    for (_, sql) in TABLES {
        db.execute(sql, [])?;
    }
    db.execute(
        "INSERT INTO publication(id,generation,retry) VALUES(1,0,0)",
        [],
    )?;
    Ok(())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct State {
    pub(crate) evidence: evidence::State,
    generation: i64,
    pub(crate) publication: Option<Publication>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Publication {
    scope: [u8; 32],
    pub(crate) retry: bool,
    pub(crate) targets: Vec<Target>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub(crate) relay: Relay,
    pub(crate) enabled: bool,
    pub(crate) outcome: Outcome,
    pub(crate) attempt: u8,
    started: Option<Timestamp>,
    failed: Option<Timestamp>,
}

impl Outcome {
    fn code(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Interrupted => "reserved",
            Self::Unconfirmed => "unconfirmed",
            Self::Failed => "failed",
            Self::Accepted => "accepted",
        }
    }
}

const RETRIES: [Duration; 2] = [Duration::from_secs(5), Duration::from_secs(30)];

impl Target {
    fn checksum(&self, scope: &[u8; 32]) -> Result<[u8; 32]> {
        let bytes = serde_json::to_vec(&(
            scope,
            self.relay.as_str(),
            self.enabled,
            self.attempt,
            self.started.map(|time| time.as_secs()),
            self.failed.map(|time| time.as_secs()),
            self.outcome.code(),
        ))?;
        Ok(Sha256::digest(bytes).into())
    }

    fn acknowledgement(&self, scope: [u8; 32]) -> Option<[u8; 32]> {
        (self.outcome == Outcome::Accepted).then(|| {
            Reservation {
                scope,
                relay: self.relay.clone(),
                attempt: self.attempt,
                started: self.started.expect("validated accepted reservation"),
            }
            .acknowledgement()
        })
    }

    fn save(&self, db: &Connection, scope: [u8; 32]) -> Result<()> {
        let seconds = |time: Timestamp| i64::try_from(time.as_secs());
        let acknowledgement = self.acknowledgement(scope);
        db.execute(
            "INSERT INTO publication_targets(relay,enabled,attempt,started,failed,outcome,acknowledgement,checksum)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
             ON CONFLICT(relay) DO UPDATE SET enabled=excluded.enabled,attempt=excluded.attempt,
                started=excluded.started,failed=excluded.failed,outcome=excluded.outcome,
                acknowledgement=excluded.acknowledgement,checksum=excluded.checksum",
            params![self.relay.as_str(),self.enabled,self.attempt,self.started.map(seconds).transpose()?,
                self.failed.map(seconds).transpose()?,self.outcome.code(),
                acknowledgement.as_ref().map(|value|value.as_slice()),self.checksum(&scope)?.as_slice()],
        )?;
        Ok(())
    }

    pub(crate) fn due(&self, retry: bool) -> Option<Timestamp> {
        if !self.enabled {
            return None;
        }
        match self.outcome {
            Outcome::Queued => Some(Timestamp::zero()),
            Outcome::Interrupted | Outcome::Unconfirmed if retry => {
                let delay = RETRIES.get(usize::from(self.attempt) - 1)?;
                Some(self.failed.or(self.started).expect("validated reservation") + *delay)
            }
            _ => None,
        }
    }
}

// Checksums bind related local decisions against accidental corruption, not
// malicious rewriting of all files. Event authenticity comes from local.proof.
fn scope(generation: i64, proof: &str, retry: bool, relays: &[&str]) -> Result<[u8; 32]> {
    let bytes = serde_json::to_vec(&(generation, proof, retry, relays))?;
    Ok(Sha256::digest(bytes).into())
}

#[derive(Clone, Debug)]
pub(crate) struct Reservation {
    scope: [u8; 32],
    pub(crate) relay: Relay,
    attempt: u8,
    started: Timestamp,
}

impl Reservation {
    pub(crate) fn check_time(&self, now: Timestamp) -> Result<()> {
        ensure!(
            now >= self.started,
            "clock precedes publication reservation"
        );
        Ok(())
    }

    fn acknowledgement(&self) -> [u8; 32] {
        Sha256::new()
            .chain_update(self.scope)
            .chain_update([self.attempt])
            .chain_update(self.started.as_secs().to_be_bytes())
            .chain_update(self.relay.as_str())
            .finalize()
            .into()
    }
}

impl Publication {
    pub(crate) fn reservation(&self, relay: &Relay) -> Result<Reservation> {
        let target = self
            .targets
            .iter()
            .find(|t| t.relay == *relay && t.enabled)
            .context("publication relay no longer selected")?;
        ensure!(
            target.outcome == Outcome::Interrupted,
            "publication attempt no longer pending"
        );
        Ok(Reservation {
            scope: self.scope,
            relay: relay.clone(),
            attempt: target.attempt,
            started: target.started.expect("validated pending reservation"),
        })
    }

    pub(crate) fn pending(&self, reservation: &Reservation) -> Result<()> {
        let current = self.reservation(&reservation.relay)?;
        ensure!(
            current.scope == reservation.scope
                && current.attempt == reservation.attempt
                && current.started == reservation.started,
            "publication or relay attempt superseded"
        );
        Ok(())
    }
}

pub(super) fn read(db: &Connection, snapshot: &Snapshot) -> Result<State> {
    let evidence = evidence::read(db, snapshot)?;
    let (generation, digest, retry): (i64, Option<Vec<u8>>, bool) = db.query_row(
        "SELECT generation,scope,retry FROM publication WHERE id=1",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    let Some(digest) = digest else {
        ensure!(
            !retry
                && !db
                    .prepare("SELECT 1 FROM publication_targets")?
                    .exists([])?,
            "publication targets or retries without consent"
        );
        return Ok(State {
            evidence,
            generation,
            publication: None,
        });
    };
    let Role::Owner(Some(proof)) = snapshot.local.role() else {
        anyhow::bail!("publication requires the current owner's signed event");
    };
    ensure!(generation > 0, "missing publication generation");
    let event = VerifiedInvitation::parse(proof)?;
    let mut statement = db.prepare(
        "SELECT relay,enabled,attempt,started,outcome,acknowledgement,failed,checksum
         FROM publication_targets ORDER BY relay",
    )?;
    let mut rows = statement.query([])?;
    let mut targets = Vec::new();
    let digest: [u8; 32] = digest
        .try_into()
        .map_err(|_| anyhow::anyhow!("invalid publication checksum length"))?;
    while let Some(row) = rows.next()? {
        ensure!(targets.len() < MAX_RELAYS, "too many publication targets");
        let text = row.get_ref(0)?.as_str()?;
        let relay = Relay::saved(text)?;
        ensure!(relay.as_str() == text, "noncanonical publication relay");
        let attempt: u8 = row.get(2)?;
        let started = row
            .get::<_, Option<i64>>(3)?
            .map(Timestamp::try_from)
            .transpose()?;
        let code = row.get_ref(4)?.as_str()?;
        let outcome = [
            Outcome::Queued,
            Outcome::Interrupted,
            Outcome::Unconfirmed,
            Outcome::Failed,
            Outcome::Accepted,
        ]
        .into_iter()
        .find(|value| value.code() == code)
        .context("unknown publication outcome")?;
        ensure!(
            usize::from(attempt) <= 1 + if retry { RETRIES.len() } else { 0 }
                && (attempt == 0) == (outcome == Outcome::Queued)
                && (attempt == 0) == started.is_none(),
            "invalid publication attempt {attempt}"
        );
        if let Some(time) = started {
            event.check_window(time)?;
        }
        let acknowledgement: Option<Vec<u8>> = row.get(5)?;
        let failed = row
            .get::<_, Option<i64>>(6)?
            .map(Timestamp::try_from)
            .transpose()?;
        ensure!(
            failed.is_some() == (outcome == Outcome::Unconfirmed)
                && failed.is_none_or(|time| Some(time) >= started),
            "invalid publication retry origin"
        );
        let target = Target {
            relay,
            enabled: row.get(1)?,
            attempt,
            started,
            outcome,
            failed,
        };
        let expected = target.acknowledgement(digest);
        ensure!(
            acknowledgement.as_deref() == expected.as_ref().map(|value| value.as_slice()),
            "publication acknowledgement for unrelated attempt"
        );
        ensure!(
            row.get_ref(7)?.as_blob()? == target.checksum(&digest)?,
            "publication target state checksum mismatch"
        );
        targets.push(target);
    }
    let urls: Vec<_> = targets.iter().map(|row| row.relay.as_str()).collect();
    ensure!(
        !urls.is_empty() && scope(generation, proof, retry, &urls)? == digest,
        "publication consent does not match signed event or targets"
    );
    Ok(State {
        evidence,
        generation,
        publication: Some(Publication {
            scope: digest,
            retry,
            targets,
        }),
    })
}

pub(super) fn invalidate(db: &Connection) -> Result<()> {
    db.execute("DELETE FROM publication_targets", [])?;
    db.execute("UPDATE publication SET scope=NULL,retry=0 WHERE id=1", [])?;
    Ok(())
}

impl Repository {
    pub(crate) fn approve_publication(
        &mut self,
        expected: &Snapshot,
        event: &VerifiedInvitation,
        relays: &[Relay],
        retry: bool,
        now: Timestamp,
    ) -> Result<Snapshot> {
        self.edit(|db, current| {
            ensure!(
                current == expected,
                "profile changed since publication review"
            );
            let Role::Owner(Some(proof)) = current.local.role() else {
                anyhow::bail!("publication requires primary owner");
            };
            event.check_window(now)?;
            ensure!(event.json() == *proof, "reviewed publication is obsolete");
            ensure!(
                (1..=MAX_RELAYS).contains(&relays.len()),
                "invalid publication target count"
            );
            let mut urls: Vec<_> = relays.iter().map(Relay::as_str).collect();
            urls.sort_unstable();
            let generation = current
                .discovery
                .generation
                .checked_add(1)
                .context("publication generation exhausted")?;
            let digest = scope(generation, proof, retry, &urls)?;
            invalidate(db)?;
            db.execute(
                "UPDATE publication SET generation=?1,scope=?2,retry=?3 WHERE id=1",
                params![generation, digest.as_slice(), retry],
            )?;
            for relay in relays {
                Target {
                    relay: relay.clone(),
                    enabled: true,
                    outcome: Outcome::Queued,
                    attempt: 0,
                    started: None,
                    failed: None,
                }
                .save(db, digest)?;
            }
            Ok(())
        })
    }

    pub(crate) fn revoke_publication(&mut self, expected: &Snapshot) -> Result<Snapshot> {
        self.edit(|db, current| {
            ensure!(current == expected, "publication changed before opt-out");
            invalidate(db)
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
            if let Some(publication) = &current.discovery.publication {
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
                .publication
                .as_ref()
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
                .publication
                .as_ref()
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
