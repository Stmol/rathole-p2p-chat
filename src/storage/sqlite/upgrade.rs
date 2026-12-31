//! Schema conversion is separate from adoption. An older candidate stays byte
//! identical until its recorded digest is retired. Only the holder of both
//! profile locks can request conversion of an adopted file. Only a verified
//! legacy roster decision can seed publication. Profiles and refresh start
//! empty. Compare all decisions, including endpoint ownership, before commit
//! and again after reopening under both locks.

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
    Ok(schema::version(&connect(path)?)? != schema::VERSION)
}

pub(in crate::storage) fn current(path: &Path) -> Result<Option<Repository>> {
    let db = connect(path)?;
    if matches!(
        schema::version(&db)?,
        schema::LEGACY | schema::V2_VERSION | schema::V3_VERSION | schema::V4_VERSION
    ) {
        return Ok(None);
    }
    Repository::verified_connection(db).map(Some)
}

/// A candidate can be left by interrupted import before the digest is
/// recorded. Legacy inputs contain no aliases or prior ID allocation.
fn initial_projection(candidate: Snapshot) -> Result<Projection> {
    use crate::domain::contact::ContactKind;
    ensure!(
        candidate.display_name.is_none(),
        "unexpected display name in migration candidate"
    );
    ensure!(
        candidate.discovery == Default::default(),
        "unexpected discovery history in migration candidate"
    );
    ensure!(
        candidate.profiles == Default::default(),
        "unexpected public profile data in migration candidate"
    );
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

/// Candidates can predate the current version. This never converts one.
pub(in crate::storage) fn projection(path: &Path) -> Result<Projection> {
    let mut db = connect(path)?;
    let tx = db.transaction()?;
    let decisions = match schema::version(&tx)? {
        schema::LEGACY => snapshot::read_v1(&tx)?,
        schema::V2_VERSION => initial_projection(snapshot::read_v2(&tx)?)?,
        schema::V3_VERSION => initial_projection(snapshot::read_v3(&tx)?)?,
        schema::V4_VERSION => initial_projection(snapshot::read_v4(&tx)?)?,
        schema::VERSION => initial_projection(snapshot::read(&tx)?)?,
        version => anyhow::bail!("unsupported SQLite schema version {version}"),
    };
    tx.commit()?;
    Ok(decisions)
}

/// v2 already assigns durable identities. Comparing only the v1 projection
/// would miss a changed alias, allocation counter or replacement grant.
#[derive(PartialEq, Eq)]
enum Source {
    V1(Projection),
    V2(Box<Snapshot>),
    V3(Box<Snapshot>),
    V4(Box<Snapshot>),
}

impl Source {
    fn read(db: &Connection) -> Result<Self> {
        match schema::version(db)? {
            schema::LEGACY => Ok(Self::V1(snapshot::read_v1(db)?)),
            schema::V2_VERSION => Ok(Self::V2(Box::new(snapshot::read_v2(db)?))),
            schema::V3_VERSION => Ok(Self::V3(Box::new(snapshot::read_v3(db)?))),
            schema::V4_VERSION => Ok(Self::V4(Box::new(snapshot::read_v4(db)?))),
            version => anyhow::bail!("unexpected SQLite upgrade source version {version}"),
        }
    }

    fn local(&self) -> &LocalIdentity {
        match self {
            Self::V1(source) => &source.local,
            Self::V2(source) | Self::V3(source) | Self::V4(source) => &source.local,
        }
    }
}

fn convert(db: &mut Connection, source: &Source, proposed: &mut Option<Snapshot>) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let write = || -> Result<Snapshot> {
        ensure!(
            Source::read(&tx)? == *source,
            "SQLite decisions changed before upgrade"
        );
        let next = match source {
            Source::V1(source) => {
                tx.execute_batch("DROP TABLE grants; DROP TABLE approvals; DROP TABLE local;")?;
                schema::install(&tx, &source.local)?;
                snapshot::populate(&tx, source)?
            }
            Source::V2(previous) | Source::V3(previous) | Source::V4(previous) => {
                if matches!(source, Source::V2(_)) {
                    schema::add_discovery(&tx)?;
                }
                if !matches!(source, Source::V4(_)) {
                    schema::add_display_name(&tx)?;
                }
                schema::add_public_profiles(&tx, &previous.discovery)?;
                let upgraded = snapshot::read(&tx)?;
                ensure!(
                    &upgraded == previous.as_ref(),
                    "profile upgrade changed existing SQLite decisions"
                );
                upgraded
            }
        };
        if matches!(source, Source::V1(_)) {
            ensure!(
                next.discovery == Default::default()
                    && next.profiles == Default::default()
                    && next.display_name.is_none(),
                "upgrade created unexpected profile data"
            );
        }
        #[cfg(test)]
        tests::interrupt(&tx, "rewrite")?;
        Ok(next)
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

fn reconcile(path: &Path, source: &Source, proposed: Option<&Snapshot>) -> Result<Repository> {
    let Some(mut repository) = current(path)? else {
        let mut db = connect(path)?;
        let tx = db.transaction()?;
        ensure!(
            Source::read(&tx)? == *source,
            "SQLite decisions changed after failed upgrade"
        );
        let version = schema::version(&tx)?;
        tx.commit()?;
        anyhow::bail!("verified intact SQLite v{version} after rollback; restart to retry upgrade")
    };
    let expected =
        proposed.context("unexpected current SQLite schema without completed upgrade")?;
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
    let source = Source::read(&tx)?;
    tx.commit()?;
    verify(source.local())?;
    #[cfg(test)]
    crate::storage::migration::checkpoint("upgrade")?;
    let mut proposed = None;
    let result = convert(&mut db, &source, &mut proposed);
    drop(db);
    let reopened = reconcile(path, &source, proposed.as_ref());
    match (result, reopened) {
        (Ok(()), verified) => verified,
        (Err(error), Ok(_)) => Err(error).context(format!(
            "verified complete SQLite v{} after uncertain commit; restart to continue",
            schema::VERSION
        )),
        (Err(error), Err(check)) => Err(error).context(format!("SQLite upgrade failed: {check:#}")),
    }
}
