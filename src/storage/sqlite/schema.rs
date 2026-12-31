//! A store lives in an existing private directory. Only creation reserves a
//! new filename. SQLite itself never receives create or URI permission.

use std::{fs, path::Path, time::Duration};

use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, MAIN_DB, OpenFlags, limits::Limit, params};

use super::{LocalIdentity, Role, discovery, evidence, profiles};

pub(super) const VERSION: i64 = 5;
pub(super) const V4_VERSION: i64 = 4;
pub(super) const V3_VERSION: i64 = 3;
pub(super) const V2_VERSION: i64 = 2;
pub(super) const LEGACY: i64 = 1;
pub(in crate::storage) const SIDECARS: [&str; 3] = ["-journal", "-wal", "-shm"];

// The v1 manifest also identifies candidates that predate the schema upgrade.
const V1: [(&str, &str); 3] = [
    (
        "approvals",
        "CREATE TABLE approvals (
        account TEXT PRIMARY KEY,
        event TEXT NOT NULL
    ) STRICT, WITHOUT ROWID",
    ),
    (
        "grants",
        "CREATE TABLE grants (
        peer TEXT PRIMARY KEY,
        account TEXT REFERENCES approvals(account)
    ) STRICT, WITHOUT ROWID",
    ),
    (
        "local",
        "CREATE TABLE local (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        account TEXT NOT NULL,
        peer TEXT NOT NULL,
        role TEXT NOT NULL CHECK (role IN ('owner', 'pending', 'linked')),
        proof TEXT CHECK (role = 'owner' OR proof IS NOT NULL)
    ) STRICT, WITHOUT ROWID",
    ),
];

const TABLES: [(&str, &str); 5] = [
    V1[0],
    (
        "contacts",
        "CREATE TABLE contacts (
        id INTEGER PRIMARY KEY,
        alias TEXT,
        account TEXT UNIQUE REFERENCES approvals(account)
    ) STRICT, WITHOUT ROWID",
    ),
    (
        "counters",
        "CREATE TABLE counters (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        contact INTEGER NOT NULL,
        grant INTEGER NOT NULL
    ) STRICT, WITHOUT ROWID",
    ),
    (
        "grants",
        "CREATE TABLE grants (
        peer TEXT PRIMARY KEY,
        id INTEGER NOT NULL UNIQUE,
        contact INTEGER NOT NULL REFERENCES contacts(id)
    ) STRICT, WITHOUT ROWID",
    ),
    V1[2],
];

// INTEGER PRIMARY KEY reserves no index number. The TEXT primary key of
// grants reserves number one even though WITHOUT ROWID omits the entry.
const INDEXES: [(&str, &str); 2] = [
    ("sqlite_autoindex_contacts_1", "contacts"),
    ("sqlite_autoindex_grants_2", "grants"),
];

#[cfg(test)]
pub(super) fn install_v1(db: &Connection, local: &LocalIdentity) -> Result<()> {
    for (_, definition) in V1 {
        db.execute(definition, [])?;
    }
    save_identity(db, local)?;
    db.pragma_update(None, "user_version", LEGACY)?;
    Ok(())
}

pub(super) fn install_v2(db: &Connection, local: &LocalIdentity) -> Result<()> {
    for (_, definition) in TABLES {
        db.execute(definition, [])?;
    }
    save_identity(db, local)?;
    db.pragma_update(None, "user_version", V2_VERSION)?;
    Ok(())
}

pub(super) fn install(db: &Connection, local: &LocalIdentity) -> Result<()> {
    install_v2(db, local)?;
    add_discovery(db)?;
    add_display_name(db)?;
    add_public_profiles(db, &discovery::State::default())
}

pub(super) fn add_discovery(db: &Connection) -> Result<()> {
    discovery::install(db)?;
    db.pragma_update(None, "user_version", V3_VERSION)?;
    Ok(())
}

const DISPLAY_NAME: &str = "display_name TEXT";

pub(super) fn add_display_name(db: &Connection) -> Result<()> {
    db.execute(&format!("ALTER TABLE local ADD COLUMN {DISPLAY_NAME}"), [])?;
    db.pragma_update(None, "user_version", V4_VERSION)?;
    Ok(())
}

pub(super) fn add_public_profiles(db: &Connection, verified: &discovery::State) -> Result<()> {
    discovery::upgrade(db, verified)?;
    profiles::install(db)?;
    db.pragma_update(None, "user_version", VERSION)?;
    Ok(())
}

pub(super) fn save_identity(db: &Connection, local: &LocalIdentity) -> Result<()> {
    let (role, proof) = match &local.role {
        Role::Owner(proof) => ("owner", proof.as_deref()),
        Role::Pending(request) => ("pending", Some(request.as_str())),
        Role::Linked(roster) => ("linked", Some(roster.as_str())),
    };
    db.execute(
        "INSERT INTO local (id, account, peer, role, proof) VALUES (1, ?1, ?2, ?3, ?4)
         ON CONFLICT(id) DO UPDATE SET account=excluded.account, role=excluded.role, proof=excluded.proof",
        params![local.account.npub(), local.peer.as_str(), role, proof],
    )?;
    Ok(())
}

pub(super) fn verify(db: &Connection) -> Result<()> {
    verify_profile(db, VERSION)
}

pub(super) fn verify_v4(db: &Connection) -> Result<()> {
    verify_profile(db, V4_VERSION)
}

pub(super) fn verify_v3(db: &Connection) -> Result<()> {
    verify_profile(db, V3_VERSION)
}

fn verify_profile(db: &Connection, version: i64) -> Result<()> {
    let mut tables = Vec::from(TABLES);
    // SQLite inserts the new column immediately before the final closing
    // parenthesis, retaining the whitespace of the historical definition.
    let updated;
    if version >= V4_VERSION {
        let local = tables
            .iter_mut()
            .find(|row| row.0 == "local")
            .expect("local manifest entry");
        let (columns, suffix) = local.1.rsplit_once(')').expect("local column list");
        updated = format!("{columns}, {DISPLAY_NAME}){suffix}");
        local.1 = &updated;
    }
    if version == VERSION {
        tables.extend(evidence::TABLES);
        tables.extend(discovery::V5_TABLES);
        tables.extend(profiles::TABLES);
    } else {
        tables.extend(discovery::TABLES);
    }
    tables.sort_unstable_by_key(|row| row.0);
    verify_schema(db, version, &tables, &INDEXES)
}

pub(super) fn verify_v2(db: &Connection) -> Result<()> {
    verify_schema(db, V2_VERSION, &TABLES, &INDEXES)
}

pub(super) fn verify_v1(db: &Connection) -> Result<()> {
    verify_schema(db, LEGACY, &V1, &[])
}

pub(super) fn version(db: &Connection) -> Result<i64> {
    Ok(db.query_row("PRAGMA user_version", [], |row| row.get(0))?)
}

fn verify_schema(
    db: &Connection,
    expected: i64,
    tables: &[(&str, &str)],
    indexes: &[(&str, &str)],
) -> Result<()> {
    let version = version(db)?;
    ensure!(
        version == expected,
        "unsupported SQLite schema version {version}"
    );
    let mut statement =
        db.prepare("SELECT type, name, tbl_name, sql FROM sqlite_schema ORDER BY name")?;
    let mut rows = statement.query([])?;
    for &(name, definition) in tables {
        let row = rows.next()?.context("incomplete SQLite schema")?;
        ensure!(
            row.get_ref(0)?.as_str()? == "table"
                && row.get_ref(1)?.as_str()? == name
                && row.get_ref(2)?.as_str()? == name
                && row.get_ref(3)?.as_str()? == definition,
            "unexpected SQLite schema at table {name}"
        );
    }
    for &(name, table) in indexes {
        let row = rows.next()?.context("missing SQLite unique index")?;
        ensure!(
            row.get_ref(0)?.as_str()? == "index"
                && row.get_ref(1)?.as_str()? == name
                && row.get_ref(2)?.as_str()? == table
                && matches!(row.get_ref(3)?, rusqlite::types::ValueRef::Null),
            "unexpected SQLite index at {name}"
        );
    }
    ensure!(
        rows.next()?.is_none(),
        "unexpected extra SQLite schema object"
    );
    ensure!(
        db.query_row("PRAGMA integrity_check(1)", [], |row| row
            .get::<_, String>(0))?
            == "ok",
        "SQLite integrity check failed"
    );
    ensure!(
        !db.prepare("PRAGMA foreign_key_check")?.exists([])?,
        "SQLite foreign key violation"
    );
    Ok(())
}

pub(super) enum Access {
    Create,
    Existing,
}

fn private_file(path: &Path, metadata: &fs::Metadata) -> Result<()> {
    ensure!(metadata.is_file(), "expected a regular file at {path:?}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(
            metadata.nlink() == 1 && metadata.mode() & 0o077 == 0,
            "expected a private, unshared SQLite file at {path:?}"
        );
    }
    Ok(())
}

pub(super) fn connect(path: &Path, access: Access) -> Result<Connection> {
    let directory = path.parent().context("missing SQLite directory")?;
    let name = path.file_name().context("missing SQLite file name")?;
    let bytes = name.as_encoded_bytes();
    ensure!(
        !SIDECARS
            .iter()
            .any(|suffix| bytes[bytes.len().saturating_sub(suffix.len())..]
                .eq_ignore_ascii_case(suffix.as_bytes())),
        "reserved SQLite sidecar filename at {path:?}"
    );
    ensure!(
        !name.as_encoded_bytes().starts_with(b"file:") && name != ":memory:",
        "expected a filesystem SQLite database"
    );
    let metadata = directory.symlink_metadata()?;
    ensure!(
        metadata.is_dir(),
        "expected a real directory at {directory:?}"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(
            metadata.mode() & 0o077 == 0,
            "expected private SQLite directory at {directory:?}"
        );
    }
    // System temporary directories can have symlinked ancestors on macOS.
    let path = directory.canonicalize()?.join(name);
    for suffix in SIDECARS {
        let mut sidecar = path.as_os_str().to_owned();
        sidecar.push(suffix);
        match fs::symlink_metadata(&sidecar) {
            Ok(metadata) if matches!(access, Access::Existing) && suffix == "-journal" => {
                private_file(Path::new(&sidecar), &metadata)?
            }
            Ok(_) => anyhow::bail!("unexpected SQLite sidecar {sidecar:?}"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| format!("could not inspect {sidecar:?}"));
            }
        }
    }
    if matches!(access, Access::Create) {
        let mut options = fs::File::options();
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.write(true).create_new(true).open(&path)?;
    }
    private_file(&path, &path.symlink_metadata()?)?;
    let db = Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.busy_timeout(Duration::ZERO)?;
    // SQLite can silently fall back to read-only when READ_WRITE fails.
    ensure!(
        !db.is_readonly(MAIN_DB)?,
        "SQLite database is read-only at {path:?}"
    );
    // Allow a 64 KiB discovery event plus row headers and identifying
    // columns. Individual document decoders enforce tighter limits.
    db.set_limit(Limit::SQLITE_LIMIT_LENGTH, 128 * 1024)?;
    db.execute_batch(
        "PRAGMA trusted_schema = OFF; PRAGMA foreign_keys = ON; PRAGMA synchronous = EXTRA;",
    )?;
    ensure!(
        db.query_row("PRAGMA foreign_keys", [], |row| row.get::<_, i64>(0))? == 1
            && db.query_row("PRAGMA synchronous", [], |row| row.get::<_, i64>(0))? == 3
            && db.query_row("PRAGMA journal_mode", [], |row| row.get::<_, String>(0))? == "delete",
        "SQLite requires enforced foreign keys, EXTRA synchronization and DELETE journal mode"
    );
    Ok(db)
}
