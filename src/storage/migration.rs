//! The legacy public documents remain authoritative until the marker switches.
//! A verified candidate is never returned to callers. Complete profiles retain
//! a second witness outside SQLite to detect accidental marker or database loss.

mod credentials;
mod files;
#[cfg(test)]
mod tests;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};
use tempfile::TempPath;

use super::{
    ProfileLock,
    account::IdentityLock,
    friends,
    sqlite::{Projection, Repository, schema::SIDECARS, upgrade},
    sync_public_parent, write_public,
};
pub(super) use credentials::{Credentials, Session};
use files::{Sources, backup, backup_exists, read, retire, sources};
pub(super) use files::{private_directory, regular};

pub(super) const MARKER: &str = "account.npub";
const ROSTER: &str = "roster.json";
const ADOPTED: &str = "sqlite-v1";
const PROGRESS: &str = "profile-migration.json";
const BACKUP: &str = "legacy-backup";
const STAGING: &str = "rathole.db.staging";
const DATABASE: &str = "rathole.db";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Progress {
    version: u8,
    phase: Phase,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Phase {
    Preparing {
        sources: Sources,
        peer: Option<String>,
        account: Option<String>,
    },
    Staging(Evidence),
    Verified {
        evidence: Evidence,
        database: [u8; 32],
    },
    Complete,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Evidence {
    sources: Sources,
    peer: String,
    account: String,
}

fn progress(directory: &Path) -> Result<Option<Phase>> {
    let path = directory.join(PROGRESS);
    if !regular(&path, true)? {
        return Ok(None);
    }
    ensure!(
        path.metadata()?.len() <= 2048,
        "oversized migration progress at {path:?}"
    );
    let bytes = fs::read(&path)?;
    let progress: Progress = serde_json::from_slice(&bytes)
        .map_err(|_| anyhow::anyhow!("invalid migration progress at {path:?}"))?;
    ensure!(
        progress.version == 1 && serde_json::to_vec(&progress)? == bytes,
        "unsupported or noncanonical migration progress at {path:?}"
    );
    Ok(Some(progress.phase))
}

fn record(directory: &Path, phase: Phase) -> Result<()> {
    write_public(
        &directory.join(PROGRESS),
        &serde_json::to_vec(&Progress { version: 1, phase })?,
    )
    .context("could not save profile migration progress")
}

fn absent(directory: &Path, name: &str) -> Result<()> {
    let path = directory.join(name);
    ensure!(
        !regular(&path, true)?,
        "unexpected profile artifact at {path:?}; verify profile before restart"
    );
    Ok(())
}

fn reject_sidecars(directory: &Path, name: &str) -> Result<()> {
    for suffix in SIDECARS {
        absent(directory, &format!("{name}{suffix}"))?
    }
    Ok(())
}

pub(super) fn complete(directory: &Path) -> Result<bool> {
    if !matches!(progress(directory)?, Some(Phase::Complete)) {
        return Ok(false);
    }
    let marker = read(directory, MARKER)?.context("missing account.npub after SQLite adoption")?;
    ensure!(
        marker == ADOPTED,
        "invalid account.npub after SQLite adoption"
    );
    absent(directory, STAGING)?;
    reject_sidecars(directory, STAGING)?;
    sync_public_parent(&directory.join(PROGRESS))?;
    Ok(true)
}

fn database_path(directory: &Path) -> Result<std::path::PathBuf> {
    let path = directory.join(DATABASE);
    ensure!(
        regular(&path, true)?,
        "missing adopted database {path:?}; restore verified profile while stopped"
    );
    Ok(path)
}

pub(super) fn repository(directory: &Path) -> Result<Repository> {
    Repository::open(&database_path(directory)?)
}

pub(super) fn current(directory: &Path, _guard: &IdentityLock) -> Result<Option<Repository>> {
    upgrade::current(&database_path(directory)?)
}

fn adopted(lock: &ProfileLock, guard: &IdentityLock, credentials: &Credentials) -> Result<Session> {
    let repository = match current(&lock.directory, guard)? {
        Some(repository) => repository,
        None => upgrade::adopted(&database_path(&lock.directory)?, lock, guard, |local| {
            credentials.verify(local).map(drop)
        })?,
    };
    credentials.session(repository)
}

fn compare(path: &Path, expected: &Projection) -> Result<()> {
    ensure!(
        upgrade::projection(path)? == *expected,
        "reopened SQLite decisions differ from verified source at {path:?}"
    );
    Ok(())
}

pub(super) fn open(
    lock: &ProfileLock,
    guard: &IdentityLock,
    credentials: &Credentials,
) -> Result<Session> {
    let directory = &lock.directory;
    if complete(directory)? {
        return adopted(lock, guard, credentials);
    }
    reject_sidecars(directory, STAGING)?;
    reject_sidecars(directory, DATABASE)?;
    let phase = progress(directory)?;
    if read(directory, MARKER)?.as_deref() == Some(ADOPTED) {
        let Some(Phase::Verified { evidence, database }) = phase else {
            anyhow::bail!("missing or inconsistent migration progress after SQLite adoption")
        };
        absent(directory, STAGING)?;
        let path = directory.join(DATABASE);
        ensure!(
            regular(&path, true)? && files::digest(&path)? == database,
            "installed database lost or changed before retirement"
        );
        let local = upgrade::projection(&path)?.local;
        credentials.verify(&local)?;
        ensure!(
            local.peer().as_str() == evidence.peer && local.account().npub() == evidence.account,
            "installed identity changed before retirement"
        );
        finish(directory, &evidence.sources)?;
        return adopted(lock, guard, credentials);
    }
    let staging = directory.join(STAGING);
    let database = directory.join(DATABASE);
    let staged = regular(&staging, true)?;
    let installed = regular(&database, true)?;
    let original = sources(directory)?;
    match &phase {
        None => ensure!(
            !staged && !installed && !backup_exists(directory)?,
            "unexpected migration artifacts without progress; restore verified profile"
        ),
        Some(Phase::Preparing { sources, .. }) => ensure!(
            !staged && !installed && *sources == original,
            "unexpected database or changed migration sources"
        ),
        Some(Phase::Staging(evidence)) => ensure!(
            !installed && original == evidence.sources,
            "unexpected installed database or changed migration sources"
        ),
        Some(Phase::Verified { evidence, .. }) => ensure!(
            staged != installed && original == evidence.sources,
            "missing or conflicting verified database or changed migration sources"
        ),
        Some(Phase::Complete) => anyhow::bail!("migration progress changed under lock"),
    }
    let plan = credentials
        .plan(directory)
        .context("could not validate account.npub and local credentials")?;
    let snapshot = friends::legacy_snapshot(directory, plan.local)?;
    let created = plan.new_device.is_some();
    let evidence = Evidence {
        sources: original,
        peer: snapshot.local.peer().as_str().to_owned(),
        account: snapshot.local.account().npub(),
    };
    match &phase {
        Some(Phase::Preparing { peer, account, .. }) => {
            ensure!(
                peer.as_ref()
                    .is_none_or(|id| !created && id == &evidence.peer)
                    && account
                        .as_ref()
                        .is_none_or(|id| plan.new_owner.is_none() && id == &evidence.account),
                "credential lost or changed during profile initialization"
            );
        }
        Some(
            Phase::Staging(previous)
            | Phase::Verified {
                evidence: previous, ..
            },
        ) => ensure!(
            !created && plan.new_owner.is_none() && *previous == evidence,
            "credential lost or changed during migration"
        ),
        None => {}
        Some(Phase::Complete) => unreachable!("completed profile handled before import"),
    }
    let preparing = |peer| Phase::Preparing {
        sources: original,
        peer,
        account: (!created && plan.new_owner.is_none()).then(|| evidence.account.clone()),
    };
    if phase.is_none() {
        record(
            directory,
            preparing((!created).then(|| evidence.peer.clone())),
        )?;
        checkpoint("prepared")?;
    }
    if let Some(device) = plan.new_device {
        credentials.device.save(&device)?;
        record(directory, preparing(Some(evidence.peer.clone())))?;
        checkpoint("device")?;
    }
    if let Some(keys) = plan.new_owner {
        credentials.owner.save(&keys)?;
        record(
            directory,
            Phase::Preparing {
                sources: original,
                peer: Some(evidence.peer.clone()),
                account: Some(evidence.account.clone()),
            },
        )?;
        checkpoint("owner")?;
    }
    credentials.verify(&snapshot.local)?;
    ensure!(
        sources(directory)? == original,
        "legacy sources changed during verification"
    );
    let starting = matches!(phase, None | Some(Phase::Preparing { .. }));
    backup(directory, &original, starting)?;
    if starting {
        checkpoint("backup")?;
        record(
            directory,
            Phase::Staging(Evidence {
                sources: original,
                peer: evidence.peer.clone(),
                account: evidence.account.clone(),
            }),
        )?;
    }
    let fingerprint = if !installed {
        if !staged {
            drop(Repository::import(&staging, &snapshot)?);
            checkpoint("import")?;
        }
        compare(&staging, &snapshot)?;
        credentials.verify(&snapshot.local)?;
        let fingerprint = files::digest(&staging)?;
        if let Some(Phase::Verified { database, .. }) = &phase {
            ensure!(
                *database == fingerprint,
                "staged database differs from verified candidate"
            );
            sync_public_parent(&directory.join(PROGRESS))?;
        } else {
            record(
                directory,
                Phase::Verified {
                    evidence,
                    database: fingerprint,
                },
            )?;
            checkpoint("verified")?;
        }
        let mut candidate = TempPath::try_from_path(&staging)?;
        candidate.disable_cleanup(true);
        candidate
            .persist_noclobber(&database)
            .map_err(|error| error.error)
            .context("could not install verified SQLite database")?;
        checkpoint("installed")?;
        fingerprint
    } else {
        let Some(Phase::Verified { database, .. }) = phase else {
            unreachable!("installed store requires verified evidence")
        };
        database
    };
    sync_public_parent(&database)?;
    ensure!(
        files::digest(&database)? == fingerprint,
        "installed database differs from verified candidate"
    );
    compare(&database, &snapshot)?;
    credentials.verify(&snapshot.local)?;
    ensure!(
        sources(directory)? == original,
        "legacy sources changed before cutover"
    );
    backup(directory, &original, false)?;
    write_public(&directory.join(MARKER), ADOPTED.as_bytes())?;
    checkpoint("marker")?;
    finish(directory, &original)?;
    let mut session = adopted(lock, guard, credentials)?;
    session.created = created;
    Ok(session)
}

fn finish(directory: &Path, original: &Sources) -> Result<()> {
    sync_public_parent(&directory.join(MARKER))?;
    retire(directory, original)?;
    record(directory, Phase::Complete)?;
    checkpoint("complete")
}

pub(super) fn checkpoint(_phase: &str) -> Result<()> {
    #[cfg(test)]
    tests::interrupt(_phase)?;
    Ok(())
}
