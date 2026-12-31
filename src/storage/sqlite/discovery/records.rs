//! Validate every stored target against its parent. Legacy and current rows
//! share outcome rules, but only a verified legacy receipt can be rebound
//! to a scope that explicitly includes kind and event ID.

use super::{
    Approved, Kind, MAX_RELAYS, Outcome, Publication, RETRIES, Relay, Role, Slot, Snapshot, Target,
};
use anyhow::{Context, Result, ensure};
use nostr::types::Timestamp;
use rusqlite::{Connection, Rows};
use sha2::{Digest, Sha256};

pub(super) fn legacy_digest(
    generation: i64,
    proof: &str,
    retry: bool,
    targets: &[Target],
) -> Result<[u8; 32]> {
    let urls: Vec<_> = targets.iter().map(|t| t.relay.as_str()).collect();
    Ok(Sha256::digest(serde_json::to_vec(&(generation, proof, retry, urls))?).into())
}

pub(super) fn legacy_slot(db: &Connection, snapshot: &Snapshot) -> Result<Slot> {
    let (generation, digest, retry): (i64, Option<[u8; 32]>, bool) = db.query_row(
        "SELECT generation,scope,retry FROM publication WHERE id=1",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    let mut statement = db.prepare(
        "SELECT relay,enabled,attempt,started,outcome,acknowledgement,failed,checksum,TRUE
         FROM publication_targets ORDER BY relay",
    )?;
    let mut rows = statement.query([])?;
    let Some(digest) = digest else {
        ensure!(
            !retry && rows.next()?.is_none(),
            "publication targets or retries without consent"
        );
        return Ok(Slot {
            generation,
            publication: None,
        });
    };
    let Role::Owner(Some(proof)) = snapshot.local.role() else {
        anyhow::bail!("publication requires the current owner's signed event");
    };
    let event = Approved::verify(snapshot, Kind::Roster, proof)?;
    let targets = read_targets(&mut rows, &event, retry, digest)?;
    ensure!(
        generation > 0 && legacy_digest(generation, proof, retry, &targets)? == digest,
        "legacy publication scope mismatch"
    );
    let scope = event.scope(generation, retry, &targets)?;
    Ok(Slot {
        generation,
        publication: Some(Box::new(Publication {
            scope,
            event: proof.as_str().into(),
            retry,
            targets,
        })),
    })
}

pub(super) fn read_slot(db: &Connection, snapshot: &Snapshot, kind: Kind) -> Result<Slot> {
    let mut parent =
        db.prepare("SELECT generation,scope,retry,event_id,event FROM publication WHERE kind=?1")?;
    let mut parents = parent.query([kind as u16])?;
    let row = parents
        .next()?
        .context("missing mandatory publication row")?;
    let generation: i64 = row.get(0)?;
    let digest: Option<[u8; 32]> = row.get(1)?;
    let retry: bool = row.get(2)?;
    let id = row.get_ref(3)?.as_str_or_null()?;
    let json = row.get_ref(4)?.as_str_or_null()?;
    let mut statement = db.prepare(
        "SELECT relay,enabled,attempt,started,outcome,acknowledgement,failed,checksum,
            generation=?2 AND event_id=?3
         FROM publication_targets WHERE kind=?1 ORDER BY relay",
    )?;
    let mut rows = statement.query(rusqlite::params![kind as u16, generation, id])?;
    let Some(digest) = digest else {
        ensure!(
            !retry && id.is_none() && json.is_none() && rows.next()?.is_none(),
            "publication data without consent"
        );
        return Ok(Slot {
            generation,
            publication: None,
        });
    };
    let json = json.context("missing approved event")?;
    let event = Approved::verify(snapshot, kind, json)?;
    ensure!(
        generation > 0 && id == Some(event.id.to_hex().as_str()),
        "publication generation or event ID mismatch"
    );
    let targets = read_targets(&mut rows, &event, retry, digest)?;
    let scope = event.scope(generation, retry, &targets)?;
    ensure!(
        scope.digest == digest,
        "publication consent does not match signed event or targets"
    );
    Ok(Slot {
        generation,
        publication: Some(Box::new(Publication {
            scope,
            event: json.into(),
            retry,
            targets,
        })),
    })
}

fn read_targets(
    rows: &mut Rows<'_>,
    event: &Approved<'_>,
    retry: bool,
    digest: [u8; 32],
) -> Result<Vec<Target>> {
    let mut targets = Vec::new();
    while let Some(row) = rows.next()? {
        ensure!(targets.len() < MAX_RELAYS, "too many publication targets");
        ensure!(
            row.get::<_, bool>(8)?,
            "publication target generation or event mismatch"
        );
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
            event.check_time(time)?;
        }
        let acknowledgement: Option<[u8; 32]> = row.get(5)?;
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
        ensure!(
            acknowledgement == target.acknowledgement(digest),
            "publication acknowledgement for unrelated attempt"
        );
        ensure!(
            row.get_ref(7)?.as_blob()? == target.checksum(&digest)?,
            "publication target state checksum mismatch"
        );
        targets.push(target);
    }
    ensure!(!targets.is_empty(), "publication consent without targets");
    Ok(targets)
}
