//! Discovery evidence cannot grant chat permission or authorise publication.
//! Each kind retains its own generation after opt-out. An active approval
//! pins the exact signed bytes, independently of any editable profile cache.

mod records;
#[cfg(test)]
mod tests;
mod writes;

use super::{Repository, Role, Snapshot, evidence, profiles::metadata::Metadata, seconds};
use crate::{
    domain::account_profile::{Kind, Outcome},
    domain::nostr::{MAX_RELAYS, Relay},
    invitation::VerifiedInvitation,
};
use anyhow::{Context, Result, ensure};
use nostr::{event::EventId, types::Timestamp};
use rusqlite::{Connection, params};
use sha2::{Digest, Sha256};
use std::time::Duration;

const KINDS: [Kind; 2] = [Kind::Roster, Kind::Metadata];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct State {
    pub(crate) evidence: evidence::State,
    roster: Slot,
    metadata: Slot,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Slot {
    generation: i64,
    publication: Option<Box<Publication>>,
}

impl State {
    pub(crate) fn has_publication(&self) -> bool {
        KINDS
            .into_iter()
            .any(|kind| self.publication(kind).is_some())
    }

    fn slot(&self, kind: Kind) -> &Slot {
        match kind {
            Kind::Roster => &self.roster,
            Kind::Metadata => &self.metadata,
        }
    }

    pub(crate) fn publication(&self, kind: Kind) -> Option<&Publication> {
        self.slot(kind).publication.as_deref()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Scope {
    kind: Kind,
    generation: i64,
    event_id: EventId,
    digest: [u8; 32],
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Publication {
    scope: Scope,
    event: std::sync::Arc<str>,
    pub(crate) retry: bool,
    pub(crate) targets: Vec<Target>,
}

impl std::fmt::Debug for Publication {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Publication")
            .field("kind", &self.scope.kind)
            .field("event_id", &self.scope.event_id)
            .field("generation", &self.scope.generation)
            .finish_non_exhaustive()
    }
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
    fn checksum(&self, digest: &[u8; 32]) -> Result<[u8; 32]> {
        let bytes = serde_json::to_vec(&(
            digest,
            self.relay.as_str(),
            self.enabled,
            self.attempt,
            self.started.map(|time| time.as_secs()),
            self.failed.map(|time| time.as_secs()),
            self.outcome.code(),
        ))?;
        Ok(Sha256::digest(bytes).into())
    }

    fn acknowledgement(&self, digest: [u8; 32]) -> Option<[u8; 32]> {
        (self.outcome == Outcome::Accepted).then(|| {
            Sha256::new()
                .chain_update(digest)
                .chain_update([self.attempt])
                .chain_update(
                    self.started
                        .expect("validated accepted reservation")
                        .as_secs()
                        .to_be_bytes(),
                )
                .chain_update(self.relay.as_str())
                .finalize()
                .into()
        })
    }

    fn save(&self, db: &Connection, scope: Scope) -> Result<()> {
        db.execute(
            "INSERT INTO publication_targets(kind,generation,event_id,relay,enabled,attempt,started,failed,outcome,acknowledgement,checksum)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
             ON CONFLICT(kind,relay) DO UPDATE SET enabled=excluded.enabled,attempt=excluded.attempt,
                started=excluded.started,failed=excluded.failed,outcome=excluded.outcome,
                acknowledgement=excluded.acknowledgement,checksum=excluded.checksum",
            params![scope.kind as u16,scope.generation,scope.event_id.to_hex(),
                self.relay.as_str(),self.enabled,self.attempt,self.started.map(seconds).transpose()?,
                self.failed.map(seconds).transpose()?,self.outcome.code(),
                self.acknowledgement(scope.digest),self.checksum(&scope.digest)?],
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

struct Approved<'a> {
    kind: Kind,
    id: EventId,
    json: &'a str,
    window: Window,
}

enum Window {
    Roster(Box<VerifiedInvitation>),
    Metadata(Timestamp),
}

impl<'a> Approved<'a> {
    fn verify(snapshot: &Snapshot, kind: Kind, json: &'a str) -> Result<Self> {
        let Role::Owner(proof) = snapshot.local.role() else {
            anyhow::bail!("publication requires primary owner");
        };
        let (id, window) = match kind {
            Kind::Roster => {
                ensure!(
                    proof.as_deref() == Some(json),
                    "reviewed publication is obsolete"
                );
                let event = VerifiedInvitation::parse(json)?;
                (event.event().id, Window::Roster(Box::new(event)))
            }
            Kind::Metadata => {
                let event = Metadata::parse(snapshot.local.account(), json)?;
                (event.id(), Window::Metadata(event.created_at()))
            }
        };
        Ok(Self {
            kind,
            id,
            json,
            window,
        })
    }

    fn check_time(&self, time: Timestamp) -> Result<()> {
        match &self.window {
            Window::Roster(event) => event.check_window(time)?,
            Window::Metadata(created) => {
                ensure!(time >= *created, "publication precedes profile creation")
            }
        }
        Ok(())
    }

    // Digests detect inconsistent local records. The event signature, not
    // this checksum, authenticates the owner's signed bytes.
    fn scope(&self, generation: i64, retry: bool, targets: &[Target]) -> Result<Scope> {
        let urls: Vec<_> = targets.iter().map(|t| t.relay.as_str()).collect();
        let bytes = serde_json::to_vec(&(
            self.kind as u16,
            generation,
            self.id.to_hex(),
            self.json,
            retry,
            urls,
        ))?;
        Ok(Scope {
            kind: self.kind,
            generation,
            event_id: self.id,
            digest: Sha256::digest(bytes).into(),
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Reservation {
    scope: Scope,
    relay: Relay,
    attempt: u8,
    started: Timestamp,
}

impl Reservation {
    pub(crate) fn kind(&self) -> Kind {
        self.scope.kind
    }

    pub(crate) fn relay(&self) -> &Relay {
        &self.relay
    }

    pub(crate) fn check_time(&self, now: Timestamp) -> Result<()> {
        ensure!(
            now >= self.started,
            "clock precedes publication reservation"
        );
        Ok(())
    }
}

impl Publication {
    pub(crate) fn event_json(&self) -> &str {
        &self.event
    }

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
        ensure!(
            &self.reservation(&reservation.relay)? == reservation,
            "publication or relay attempt superseded"
        );
        Ok(())
    }

    fn save(&self, db: &Connection) -> Result<()> {
        db.execute("UPDATE publication SET generation=?1,scope=?2,retry=?3,event_id=?4,event=?5 WHERE kind=?6",
              params![self.scope.generation,self.scope.digest,self.retry,self.scope.event_id.to_hex(),self.event.as_ref(),self.scope.kind as u16])?;
        for target in &self.targets {
            target.save(db, self.scope)?;
        }
        Ok(())
    }
}

pub(super) fn invalidate(db: &Connection, kind: Kind) -> Result<()> {
    db.execute(
        "DELETE FROM publication_targets WHERE kind=?1",
        [kind as u16],
    )?;
    db.execute(
        "UPDATE publication SET scope=NULL,retry=0,event_id=NULL,event=NULL WHERE kind=?1",
        [kind as u16],
    )?;
    Ok(())
}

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

pub(super) const V5_TABLES: [(&str, &str); 2] = [
    (
        "publication",
        "CREATE TABLE publication (
        kind INTEGER PRIMARY KEY CHECK(kind IN (0,32187)),
        generation INTEGER NOT NULL CHECK(generation>=0),
        event_id TEXT,
        event TEXT,
        scope BLOB,
        retry INTEGER NOT NULL CHECK(retry IN (0,1))
    ) STRICT, WITHOUT ROWID",
    ),
    (
        "publication_targets",
        "CREATE TABLE publication_targets (
        kind INTEGER NOT NULL REFERENCES publication(kind),
        generation INTEGER NOT NULL,
        event_id TEXT NOT NULL,
        relay TEXT NOT NULL,
        enabled INTEGER NOT NULL CHECK(enabled IN (0,1)),
        attempt INTEGER NOT NULL,
        started INTEGER,
        failed INTEGER,
        outcome TEXT NOT NULL,
        acknowledgement BLOB,
        checksum BLOB NOT NULL,
        PRIMARY KEY(kind,relay)
    ) STRICT, WITHOUT ROWID",
    ),
];

pub(super) fn read(db: &Connection, snapshot: &Snapshot) -> Result<State> {
    Ok(State {
        evidence: evidence::read(db, snapshot)?,
        roster: records::read_slot(db, snapshot, Kind::Roster)?,
        metadata: records::read_slot(db, snapshot, Kind::Metadata)?,
    })
}

pub(super) fn read_legacy(db: &Connection, snapshot: &Snapshot) -> Result<State> {
    Ok(State {
        evidence: evidence::read(db, snapshot)?,
        roster: records::legacy_slot(db, snapshot)?,
        metadata: Slot::default(),
    })
}

const DROP_PUBLICATION: &str = "DROP TABLE publication_targets; DROP TABLE publication;";

/// Rebuild only from the source reverified inside the caller's transaction.
/// Legacy receipts have already been checked before their scope is replaced.
pub(super) fn upgrade(db: &Connection, verified: &State) -> Result<()> {
    db.execute_batch(DROP_PUBLICATION)?;
    for (_, sql) in V5_TABLES {
        db.execute(sql, [])?;
    }
    for kind in KINDS {
        let slot = verified.slot(kind);
        db.execute(
            "INSERT INTO publication(kind,generation,retry) VALUES(?1,?2,0)",
            params![kind as u16, slot.generation],
        )?;
        if let Some(job) = &slot.publication {
            job.save(db)?;
        }
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn downgrade(db: &Connection, verified: &State) -> Result<()> {
    assert_eq!(verified.metadata, Slot::default());
    db.execute_batch(DROP_PUBLICATION)?;
    for (_, sql) in &TABLES[2..] {
        db.execute(sql, [])?;
    }
    db.execute(
        "INSERT INTO publication(id,generation,retry) VALUES(1,?1,0)",
        [verified.roster.generation],
    )?;
    if let Some(job) = verified.publication(Kind::Roster) {
        let digest =
            records::legacy_digest(job.scope.generation, &job.event, job.retry, &job.targets)?;
        db.execute(
            "UPDATE publication SET scope=?1,retry=?2",
            params![digest, job.retry],
        )?;
        for target in &job.targets {
            db.execute("INSERT INTO publication_targets(relay,enabled,attempt,started,failed,outcome,acknowledgement,checksum)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
             params![target.relay.as_str(),target.enabled,target.attempt,target.started.map(seconds).transpose()?,
                 target.failed.map(seconds).transpose()?,target.outcome.code(),target.acknowledgement(digest),target.checksum(&digest)?])?;
        }
    }
    Ok(())
}
