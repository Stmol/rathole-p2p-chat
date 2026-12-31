//! Schema conversion is separate from adoption. A v1 candidate stays byte
//! identical until its recorded digest is retired. Only the holder of both
//! profile locks can request conversion of an adopted file.

#[cfg(test)]
pub(in crate::storage) mod tests;

use super::{LocalIdentity, Projection, Repository, Snapshot, schema, snapshot};
use crate::storage::{ProfileLock, account::IdentityLock};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, TransactionBehavior};
use std::path::Path;

fn connect(path: &Path) -> Result<Connection> {
    schema::connect(path, schema::Access::Existing)
        .with_context(|| format!("could not open SQLite database {path:?}"))
}

#[cfg(test)]
pub(in crate::storage) fn required(path: &Path) -> Result<bool> {
    schema::legacy(&connect(path)?)
}

pub(in crate::storage) fn current(path: &Path) -> Result<Option<Repository>> {
    let db = connect(path)?;
    if schema::legacy(&db)? {
        return Ok(None);
    }
    Repository::verified_connection(db).map(Some)
}

/// A v2 candidate can be left by interrupted import before the digest is
/// recorded. Legacy inputs contain no aliases or prior ID allocation.
fn initial_projection(candidate: Snapshot) -> Result<Projection> {
    use crate::domain::contact::ContactKind;
    let contacts = candidate
        .approvals
        .iter()
        .map(|row| ContactKind::Verified(row.account()))
        .chain(candidate.devices.iter().cloned().map(ContactKind::Device));
    let mut last_contact = 0;
    for (row, expected) in candidate.identities().zip(contacts) {
        last_contact += 1;
        ensure!(
            row.alias.is_none() && row.kind == expected && row.id.get() == last_contact,
            "unexpected contact identity or alias in migration candidate"
        );
    }
    let mut last_grant = 0;
    for (_, grant) in candidate.grants() {
        last_grant += 1;
        ensure!(
            grant.id.get() == last_grant,
            "unexpected grant identity in migration candidate"
        );
    }
    ensure!(
        candidate.counters == (last_contact, last_grant),
        "unexpected allocation history in migration candidate"
    );
    Ok(candidate.projection())
}

/// Candidates can be either version. This operation never converts one.
pub(in crate::storage) fn projection(path: &Path) -> Result<Projection> {
    let mut db = connect(path)?;
    let tx = db.transaction()?;
    let decisions = if schema::legacy(&tx)? {
        snapshot::read_v1(&tx)?
    } else {
        initial_projection(snapshot::read(&tx)?)?
    };
    tx.commit()?;
    Ok(decisions)
}

fn convert(
    db: &mut Connection,
    source: &Projection,
    proposed: &mut Option<Snapshot>,
) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let write = || -> Result<Snapshot> {
        ensure!(
            snapshot::read_v1(&tx)? == *source,
            "SQLite v1 decisions changed before upgrade"
        );
        tx.execute_batch("DROP TABLE grants; DROP TABLE approvals; DROP TABLE local;")?;
        schema::install(&tx, &source.local)?;
        #[cfg(test)]
        tests::interrupt(&tx, "rewrite")?;
        snapshot::populate(&tx, source)
    };
    match write() {
        Ok(next) => {
            *proposed = Some(next);
            tx.commit().context("SQLite schema upgrade commit failed")?;
            #[cfg(test)]
            tests::interrupt(db, "committed")?;
            Ok(())
        }
        Err(error) => match tx.rollback() {
            Ok(()) => Err(error),
            Err(rollback) => {
                Err(error).context(format!("SQLite schema rollback failed: {rollback}"))
            }
        },
    }
}

fn reconcile(path: &Path, source: &Projection, proposed: Option<&Snapshot>) -> Result<Repository> {
    let Some(mut repository) = current(path)? else {
        ensure!(
            projection(path)? == *source,
            "SQLite v1 decisions changed after failed upgrade"
        );
        anyhow::bail!("verified intact SQLite v1 after rollback; restart to retry upgrade")
    };
    let expected = proposed.context("unexpected SQLite v2 without completed upgrade")?;
    ensure!(
        repository.load()? == *expected,
        "reopened SQLite upgrade differs from verified decisions"
    );
    Ok(repository)
}

pub(in crate::storage) fn adopted(
    path: &Path,
    profile: &ProfileLock,
    _identity: &IdentityLock,
    verify: impl FnOnce(&LocalIdentity) -> Result<()>,
) -> Result<Repository> {
    ensure!(
        path.parent() == Some(&profile.directory),
        "upgrade path outside locked profile"
    );
    let mut db = connect(path)?;
    let tx = db.transaction()?;
    let source = snapshot::read_v1(&tx)?;
    tx.commit()?;
    verify(&source.local)?;
    #[cfg(test)]
    crate::storage::migration::checkpoint("upgrade")?;
    let mut proposed = None;
    let result = convert(&mut db, &source, &mut proposed);
    drop(db);
    let reopened = reconcile(path, &source, proposed.as_ref());
    match (result, reopened) {
        (Ok(()), verified) => verified,
        (Err(error), Ok(_)) => Err(error)
            .context("verified complete SQLite v2 after uncertain commit; restart to continue"),
        (Err(error), Err(check)) => Err(error).context(format!("SQLite upgrade failed: {check:#}")),
    }
}
