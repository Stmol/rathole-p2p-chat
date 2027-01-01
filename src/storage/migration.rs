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
    ProfileLock, Recovery,
    account::IdentityLock,
    friends,
    sqlite::{Projection, Repository, schema::SIDECARS, upgrade},
    sync_public_parent, write_public,
};
pub(super) use credentials::{Credentials, Session};
use files::{Sources, backup, backup_exists, read, retire, sources};
pub(super) use files::{private_directory, regular};
pub(super) use files::{settings_directory, settings_file};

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
        anyhow::Error::new(Recovery::Incomplete)
            .context(format!("oversized migration progress at {path:?}"))
    );
    let bytes = fs::read(&path)?;
    let progress: Progress = serde_json::from_slice(&bytes)
        .map_err(|_| anyhow::anyhow!("invalid migration progress at {path:?}"))
        .context(Recovery::Incomplete)?;
    ensure!(
        progress.version == 1 && serde_json::to_vec(&progress)? == bytes,
        anyhow::Error::new(Recovery::Incomplete).context(format!(
            "unsupported or noncanonical migration progress at {path:?}"
        ))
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
    let marker = read(directory, MARKER)?
        .context("missing account.npub after SQLite adoption")
        .context(Recovery::Incomplete)?;
    ensure!(
        marker == ADOPTED,
        anyhow::Error::new(Recovery::Incomplete)
            .context("invalid account.npub after SQLite adoption")
    );
    absent(directory, STAGING).context(Recovery::Incomplete)?;
    reject_sidecars(directory, STAGING).context(Recovery::Incomplete)?;
    sync_public_parent(&directory.join(PROGRESS))?;
    Ok(true)
}

fn database_path(directory: &Path) -> Result<std::path::PathBuf> {
    let path = directory.join(DATABASE);
    ensure!(
        regular(&path, true)?,
        anyhow::Error::new(Recovery::MissingDatabase)
            .context(format!("missing adopted database {path:?}"))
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

/// Only a closed, committed database can occupy the resumable staging name.
/// A crash in SQLite construction leaves a private directory with no authority.
fn build_candidate(directory: &Path, staging: &Path, snapshot: &Projection) -> Result<()> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(".rathole-import-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let scratch = builder.tempdir_in(directory)?;
    let path = scratch.path().join(DATABASE);
    drop(Repository::import(&path, snapshot)?);
    reject_sidecars(scratch.path(), DATABASE)?;
    TempPath::try_from_path(&path)?
        .persist_noclobber(staging)
        .map_err(|error| error.error)
        .context("could not stage committed profile")?;
    sync_public_parent(staging)?;
    scratch
        .close()
        .context("could not retire migration workspace")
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
    reject_sidecars(directory, STAGING).context(Recovery::Incomplete)?;
    reject_sidecars(directory, DATABASE).context(Recovery::Incomplete)?;
    let phase = progress(directory)?;
    if read(directory, MARKER)?.as_deref() == Some(ADOPTED) {
        let Some(Phase::Verified { evidence, database }) = phase else {
            return Err(anyhow::anyhow!(
                "missing or inconsistent migration progress after SQLite adoption"
            )
            .context(Recovery::Incomplete));
        };
        absent(directory, STAGING).context(Recovery::Incomplete)?;
        let path = directory.join(DATABASE);
        ensure!(
            regular(&path, true)? && files::digest(&path)? == database,
            anyhow::Error::new(Recovery::Incomplete)
                .context("installed database lost or changed before retirement")
        );
        let local = upgrade::projection(&path)?.local;
        credentials.verify(&local)?;
        ensure!(
            local.peer().as_str() == evidence.peer && local.account().npub() == evidence.account,
            anyhow::Error::new(Recovery::Incomplete)
                .context("installed identity changed before retirement")
        );
        finish(directory, &evidence.sources)?;
        return adopted(lock, guard, credentials);
    }
    let staging = directory.join(STAGING);
    let database = directory.join(DATABASE);
    let staged = regular(&staging, true)?;
    let installed = regular(&database, true)?;
    let original = sources(directory)?;
    if let Some(prior) = match &phase {
        Some(Phase::Preparing { sources, .. }) => Some(sources),
        Some(Phase::Staging(evidence) | Phase::Verified { evidence, .. }) => {
            Some(&evidence.sources)
        }
        _ => None,
    } {
        ensure!(prior == &original, Recovery::Sources);
    }
    match &phase {
        None => ensure!(
            !staged && !installed && !backup_exists(directory)?,
            anyhow::Error::new(Recovery::Incomplete).context(
                "unexpected migration artifacts without progress; restore verified profile"
            )
        ),
        Some(Phase::Preparing { .. }) => ensure!(!staged && !installed, Recovery::Incomplete),
        Some(Phase::Staging(_)) => ensure!(!installed, Recovery::Incomplete),
        Some(Phase::Verified { .. }) => ensure!(staged != installed, Recovery::Incomplete),
        Some(Phase::Complete) => anyhow::bail!("migration progress changed under lock"),
    }
    let plan = credentials
        .plan(directory)
        .context("could not validate account.npub and local credentials")
        .context(Recovery::Credentials)?;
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
                anyhow::Error::new(Recovery::Credentials)
                    .context("credential lost or changed during profile initialization")
            );
        }
        Some(
            Phase::Staging(previous)
            | Phase::Verified {
                evidence: previous, ..
            },
        ) => ensure!(
            !created && plan.new_owner.is_none() && *previous == evidence,
            anyhow::Error::new(Recovery::Credentials)
                .context("credential lost or changed during migration")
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
        anyhow::Error::new(Recovery::Sources).context("legacy sources changed during verification")
    );
    let starting = matches!(phase, None | Some(Phase::Preparing { .. }));
    backup(directory, &original, starting).context(Recovery::Sources)?;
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
            build_candidate(directory, &staging, &snapshot).context(Recovery::Incomplete)?;
            checkpoint("import")?;
        }
        compare(&staging, &snapshot).context(Recovery::Incomplete)?;
        credentials.verify(&snapshot.local)?;
        let fingerprint = files::digest(&staging)?;
        if let Some(Phase::Verified { database, .. }) = &phase {
            ensure!(
                *database == fingerprint,
                anyhow::Error::new(Recovery::Incomplete)
                    .context("staged database differs from verified candidate")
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
        anyhow::Error::new(Recovery::Incomplete)
            .context("installed database differs from verified candidate")
    );
    compare(&database, &snapshot).context(Recovery::Incomplete)?;
    credentials.verify(&snapshot.local)?;
    ensure!(
        sources(directory)? == original,
        anyhow::Error::new(Recovery::Sources).context("legacy sources changed before cutover")
    );
    backup(directory, &original, false).context(Recovery::Sources)?;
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
