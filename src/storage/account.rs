//! Every writer enters with the profile guard and takes identity second.
//! Inspection may read an adopted profile while the TUI holds the profile
//! guard. It releases identity before attempting any first-use migration.

use anyhow::{Context, Result, ensure};
use nostr::key::Keys;
use std::{
    fs::File,
    path::Path,
    thread,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

use super::{
    ProfileLock, StorageProfile,
    migration::{self, Credentials, Session},
    sqlite::{Repository, Role},
};
use crate::{
    domain::identity::{AccountId, PeerId},
    invitation::{ConfirmedInvitation, VerifiedInvitation, request::Request},
    network::identity::restore_secret,
};

#[derive(Debug, thiserror::Error)]
#[error(
    "device link pending; repeat devices request for the same owner or complete devices link. If declined, use a fresh device identity"
)]
pub(crate) struct PendingLink;

pub(crate) enum Authority {
    Owner {
        keys: Keys,
        roster: Option<Box<VerifiedInvitation>>,
    },
    Linked(Box<VerifiedInvitation>),
}

impl Authority {
    pub(crate) fn signer(&self) -> Result<&Keys> {
        match self {
            Self::Owner { keys, .. } => Ok(keys),
            Self::Linked(_) => anyhow::bail!("linked devices cannot sign account rosters"),
        }
    }

    pub(crate) fn roster(&self) -> Option<&VerifiedInvitation> {
        match self {
            Self::Owner { roster, .. } => roster.as_deref(),
            Self::Linked(event) => Some(event),
        }
    }
}

pub(crate) struct Identity {
    pub device: Zeroizing<[u8; 32]>,
    pub created: bool,
    pub account_id: AccountId,
    pub authority: Authority,
}

const WAIT: Duration = Duration::from_secs(5);
const RETRY: Duration = Duration::from_millis(20);

pub(super) struct IdentityLock {
    _file: File,
}

impl IdentityLock {
    pub(super) fn acquire(directory: &Path) -> Result<Self> {
        Self::acquire_while(directory, || true)
    }

    fn acquire_while(directory: &Path, active: impl Fn() -> bool) -> Result<Self> {
        let start = Instant::now();
        let file = super::open_lock(directory, "identity.lock")?;
        loop {
            ensure!(active(), "identity check cancelled");
            match file.try_lock() {
                Ok(()) => return Ok(Self { _file: file }),
                Err(std::fs::TryLockError::WouldBlock) if start.elapsed() < WAIT => {
                    thread::sleep(RETRY)
                }
                Err(error) => {
                    return Err(error).with_context(|| {
                        format!("could not lock local identity in {directory:?}")
                    });
                }
            }
        }
    }

    fn with_profile<T>(
        profile: StorageProfile,
        lock: &ProfileLock,
        operation: impl FnOnce(Session) -> Result<T>,
    ) -> Result<T> {
        let guard = Self::acquire(&lock.directory)?;
        let credentials = Credentials::new(profile, &lock.directory)?;
        operation(migration::open(lock, &guard, &credentials)?)
    }
}

pub(crate) fn inspect(profile: StorageProfile, directory: &Path) -> Result<Identity> {
    let start = Instant::now();
    loop {
        {
            let guard = IdentityLock::acquire(directory)?;
            #[cfg(test)]
            migration::checkpoint("inspect")?;
            if migration::complete(directory)?
                && let Some(repository) = migration::current(directory, &guard)?
            {
                let credentials = Credentials::new(profile, directory)?;
                return Ok(credentials.session(repository)?.active()?.0);
            }
        }
        match ProfileLock::acquire(directory) {
            Ok(lock) => return Ok(bootstrap(profile, &lock)?.0),
            Err(error)
                if matches!(
                    error.downcast_ref::<std::fs::TryLockError>(),
                    Some(std::fs::TryLockError::WouldBlock)
                ) && start.elapsed() < WAIT =>
            {
                thread::sleep(RETRY)
            }
            Err(error) => return Err(error),
        }
    }
}

pub(crate) fn bootstrap(
    profile: StorageProfile,
    lock: &ProfileLock,
) -> Result<(Identity, Repository)> {
    IdentityLock::with_profile(profile, lock, Session::active)
}

pub(crate) fn reopen(lock: &ProfileLock) -> Result<Repository> {
    ensure!(
        migration::complete(&lock.directory)?,
        "profile adoption is incomplete"
    );
    migration::repository(&lock.directory)
}

/// A detached check can neither initialise nor upgrade storage. Classify
/// the current role before reading the keychain. Check the same local proof
/// again after credential access, without holding SQLite across that wait.
pub(crate) fn publication_state(
    profile: StorageProfile,
    lock: &ProfileLock,
    active: impl Fn() -> bool,
) -> Result<(Identity, super::sqlite::Snapshot)> {
    let read = || {
        let _access = lock.database_access();
        ensure!(active(), "publication check cancelled");
        reopen(lock)?.load()
    };
    let _identity = IdentityLock::acquire_while(&lock.directory, &active)?;
    let local = read()?.local;
    let Role::Owner(_) = local.role() else {
        anyhow::bail!("publication requires a primary")
    };
    let credentials = Credentials::new(profile, &lock.directory)?;
    let (device, keys) = credentials.verify(&local)?;
    let snapshot = read()?;
    ensure!(
        snapshot.local == local,
        "owner changed while checking publication"
    );
    Ok((Identity::verified(&local, device, false, keys)?, snapshot))
}

pub(crate) fn request(
    profile: StorageProfile,
    lock: &ProfileLock,
    owner: AccountId,
) -> Result<(PeerId, String)> {
    IdentityLock::with_profile(profile, lock, |mut session| {
        let request = match session.local.role() {
            Role::Pending(request) => {
                ensure!(
                    session.local.account() == owner,
                    "pending request does not match owner or local device"
                );
                request.clone()
            }
            Role::Linked(_) => anyhow::bail!("profile already linked"),
            Role::Owner(_) => {
                ensure!(
                    session.local.account() != owner,
                    "cannot request a link to this profile's own account"
                );
                let request = Request::create(owner, &restore_secret(session.device.as_ref())?)?;
                session
                    .repository
                    .request(&session.local, owner, &request)?;
                request
            }
        };
        Ok((session.local.peer().clone(), request))
    })
}

pub(crate) fn link(
    profile: StorageProfile,
    lock: &ProfileLock,
    invitation: ConfirmedInvitation,
) -> Result<()> {
    ensure!(
        migration::regular(&lock.directory.join(migration::MARKER), false)?,
        "run devices request on this device before linking"
    );
    IdentityLock::with_profile(profile, lock, |mut session| {
        session.repository.link(&session.local, invitation)
    })
}
