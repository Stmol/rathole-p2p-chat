//! Only the four named public documents may enter the backup. The digest
//! array records absence too, so a retry cannot add or omit a source.

use super::{BACKUP, MARKER, ROSTER};
use crate::storage::Recovery;
use crate::{
    invitation::MAX_EVENT_BYTES,
    storage::{create_private_directory, friends, sync_public_parent, write_public},
};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, Metadata},
    io::ErrorKind,
    path::Path,
};

fn metadata(path: &Path) -> Result<Option<Metadata>> {
    match path.symlink_metadata() {
        Ok(metadata) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                ensure!(
                    metadata.uid() == rustix::process::geteuid().as_raw(),
                    anyhow::Error::new(Recovery::Permissions)
                        .context(format!("unexpected owner at {path:?}"))
                );
            }
            Ok(Some(metadata))
        }
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("could not inspect {path:?}")),
    }
}

pub(in crate::storage) fn regular(path: &Path, private: bool) -> Result<bool> {
    let Some(metadata) = metadata(path)? else {
        return Ok(false);
    };
    check_file(path, &metadata, private)?;
    Ok(true)
}

fn check_file(path: &Path, metadata: &Metadata, private: bool) -> Result<()> {
    ensure!(
        metadata.is_file(),
        anyhow::Error::new(Recovery::Permissions)
            .context(format!("expected regular file at {path:?}"))
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(
            metadata.nlink() == 1,
            anyhow::Error::new(Recovery::Permissions)
                .context(format!("refusing hard-linked file at {path:?}"))
        );
        let prohibited = if private { 0o077 } else { 0o022 };
        ensure!(
            metadata.mode() & prohibited == 0,
            anyhow::Error::new(Recovery::Permissions)
                .context(format!("unsafe file permissions at {path:?}"))
        );
    }
    #[cfg(not(unix))]
    let _ = private;
    Ok(())
}

pub(in crate::storage) fn settings_directory(path: &Path) -> Result<bool> {
    let Some(info) = metadata(path)? else {
        return Ok(false);
    };
    ensure!(
        info.is_dir(),
        anyhow::Error::new(Recovery::Permissions)
            .context(format!("expected a settings directory at {path:?}"))
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(info.mode() & 0o022 == 0, Recovery::Permissions);
    }
    Ok(true)
}

pub(in crate::storage) fn settings_file(path: &Path) -> Result<Option<File>> {
    if !settings_directory(path.parent().expect("settings have a parent"))? {
        return Ok(None);
    }
    let Some(expected) = metadata(path)? else {
        return Ok(None);
    };
    check_file(path, &expected, false)?;
    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use rustix::fs::OFlags;
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits().cast_signed());
    }
    let file = options
        .open(path)
        .with_context(|| format!("could not read {path:?}"))?;
    let opened = file.metadata()?;
    check_file(path, &opened, false)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(
            opened.uid() == expected.uid()
                && opened.dev() == expected.dev()
                && opened.ino() == expected.ino(),
            Recovery::Permissions
        );
    }
    Ok(Some(file))
}

pub(in crate::storage) fn private_directory(path: &Path, restrict_legacy: bool) -> Result<()> {
    let metadata =
        metadata(path)?.with_context(|| format!("missing profile directory {path:?}"))?;
    ensure!(metadata.is_dir(), "expected real directory at {path:?}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let mode = metadata.mode() & 0o7777;
        if mode != 0o700 {
            ensure!(
                restrict_legacy && mode & 0o7022 == 0 && mode & 0o700 == 0o700,
                anyhow::Error::new(Recovery::Permissions)
                    .context(format!("unsafe directory permissions {mode:o} at {path:?}"))
            );
            restrict_directory(path, &metadata)?;
        }
    }
    #[cfg(not(unix))]
    let _ = restrict_legacy;
    Ok(())
}

#[cfg(unix)]
pub(super) fn restrict_directory(path: &Path, expected: &Metadata) -> Result<()> {
    use rustix::fs::OFlags;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
    let directory = File::options()
        .read(true)
        .custom_flags((OFlags::DIRECTORY | OFlags::NOFOLLOW).bits().cast_signed())
        .open(path)
        .with_context(|| format!("could not open profile directory {path:?}"))?;
    let actual = directory.metadata()?;
    ensure!(
        actual.dev() == expected.dev()
            && actual.ino() == expected.ino()
            && actual.uid() == rustix::process::geteuid().as_raw()
            && (actual.mode() == expected.mode() || actual.mode() & 0o7777 == 0o700),
        "profile directory changed before restriction at {path:?}"
    );
    directory.set_permissions(fs::Permissions::from_mode(0o700))?;
    directory.sync_all()?;
    Ok(())
}

pub(super) fn read(directory: &Path, name: &str) -> Result<Option<String>> {
    let path = directory.join(name);
    if !regular(&path, false)? {
        return Ok(None);
    }
    let limit = if name == MARKER {
        MAX_EVENT_BYTES + "pending-v1\n".len()
    } else {
        MAX_EVENT_BYTES
    };
    ensure!(
        path.metadata()?.len() <= u64::try_from(limit)?,
        "{name} exceeds {limit} bytes"
    );
    Ok(Some(
        fs::read_to_string(&path).with_context(|| format!("could not read {path:?}"))?,
    ))
}

const DOCUMENTS: [&str; 4] = [MARKER, ROSTER, "friends.json", "contacts.toml"];
pub(super) type Sources = [Option<[u8; 32]>; DOCUMENTS.len()];

pub(super) fn digest(path: &Path) -> Result<[u8; 32]> {
    use std::io::Read;
    let mut file = File::open(path).with_context(|| format!("could not read {path:?}"))?;
    let mut digest = Sha256::new();
    let mut buffer = [0; 8192];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    Ok(digest.finalize().into())
}

pub(super) fn sources(directory: &Path) -> Result<Sources> {
    let mut result = [None; DOCUMENTS.len()];
    for (name, slot) in DOCUMENTS.into_iter().zip(&mut result) {
        let path = directory.join(name);
        let source = |error: anyhow::Error| {
            if name == ROSTER {
                error.context(crate::storage::ProfileIssue::LegacyRoster)
            } else {
                error
            }
        };
        if regular(&path, false).map_err(source)? {
            if name == "friends.json" {
                ensure!(
                    path.metadata()?.len() <= friends::MAX_BYTES,
                    "friends.json exceeds {} bytes",
                    friends::MAX_BYTES
                );
            }
            *slot = Some(digest(&path).map_err(source)?);
        }
    }
    Ok(result)
}

pub(super) fn backup_exists(directory: &Path) -> Result<bool> {
    let path = directory.join(BACKUP);
    if metadata(&path)?.is_none() {
        return Ok(false);
    }
    private_directory(&path, false)?;
    Ok(true)
}

pub(super) fn backup(directory: &Path, expected: &Sources, writing: bool) -> Result<()> {
    let path = directory.join(BACKUP);
    let exists = backup_exists(directory)?;
    if expected.iter().all(Option::is_none) {
        ensure!(!exists, "unexpected legacy backup {path:?}");
        return Ok(());
    }
    if !exists {
        ensure!(writing, "missing legacy backup {path:?}");
        create_private_directory(&path)?;
        private_directory(&path, false)?;
    }
    for entry in path.read_dir()? {
        let entry = entry?;
        ensure!(
            DOCUMENTS.iter().any(|name| entry.file_name() == *name),
            "unexpected file in {path:?}"
        );
    }
    for (name, hash) in DOCUMENTS.into_iter().zip(expected) {
        let target = path.join(name);
        let exists = regular(&target, true)?;
        if let Some(hash) = hash {
            if !exists {
                ensure!(writing, "missing public backup {target:?}");
                let bytes = fs::read(directory.join(name))?;
                ensure!(
                    Sha256::digest(&bytes)[..] == hash[..],
                    "source changed during backup of {name}"
                );
                write_public(&target, &bytes)?;
            }
        } else {
            ensure!(!exists, "unexpected public backup {target:?}");
        }
    }
    ensure!(
        &sources(&path)? == expected,
        "public backup differs from verified source"
    );
    sync_public_parent(&path.join(MARKER))?;
    sync_public_parent(&path)
}

pub(super) fn retire(directory: &Path, expected: &Sources) -> Result<()> {
    backup(directory, expected, false)?;
    let remaining = sources(directory)?;
    for ((name, actual), expected) in DOCUMENTS.into_iter().zip(remaining).zip(expected).skip(1) {
        if actual.is_some() {
            ensure!(
                &actual == expected,
                "legacy document changed before retirement: {name}"
            );
            let path = directory.join(name);
            fs::remove_file(&path).with_context(|| format!("could not retire {path:?}"))?;
            super::checkpoint("retired")?;
        }
    }
    sync_public_parent(&directory.join(MARKER))
}
