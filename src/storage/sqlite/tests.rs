mod ownership;
mod profile;
mod profiles;

use std::{fs, path::Path};

use iroh::SecretKey;
use nostr::{
    event::{EventBuilder, FinalizeEvent, Tag},
    key::Keys,
    types::Timestamp,
};
use rusqlite::{Connection, ErrorCode};
use tempfile::TempDir;

use super::{Edit, LocalIdentity, Repository, Role, schema};
use crate::{
    domain::identity::{AccountId, PeerId},
    invitation::{
        IDENTIFIER, KIND, MAX_EVENT_BYTES, VerifiedInvitation, request::Request, test_roster,
    },
    network::identity::peer_id_from_secret,
    storage::test_process,
};

fn directory() -> TempDir {
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    builder.tempdir().unwrap()
}

fn peer() -> PeerId {
    peer_id_from_secret(&SecretKey::generate())
}

fn account() -> AccountId {
    AccountId::from_public_key(Keys::generate().public_key()).unwrap()
}

fn owner() -> LocalIdentity {
    LocalIdentity::new(account(), peer(), Role::Owner(None)).unwrap()
}

fn roster(
    keys: &Keys,
    devices: &[&SecretKey],
    revoked: &[PeerId],
    revision: u64,
) -> VerifiedInvitation {
    test_roster(keys, devices, revoked, revision)
        .into_verified(Timestamp::from_secs(revision))
        .unwrap()
}

fn approve(repo: &mut Repository, event: &VerifiedInvitation) -> anyhow::Result<()> {
    let now = Timestamp::from_secs(100);
    repo.accept_with_clock(
        event.clone().confirm(event.account(), now)?,
        || now,
        |_, _| Ok(()),
    )
    .map(drop)
}

impl Repository {
    fn add_device(&mut self, peer: &PeerId) -> anyhow::Result<()> {
        let expected = self.load()?;
        self.apply(&expected, Edit::Add(peer.clone())).map(drop)
    }

    fn remove(&mut self, expected: &super::Snapshot, peer: &PeerId) -> anyhow::Result<()> {
        self.apply(expected, Edit::Remove(expected.owner(peer).unwrap().id))
            .map(drop)
    }
}

#[test]
fn linked_device_cannot_replay_or_renew_past_a_discovered_withdrawal() {
    let dir = directory();
    let path = dir.path().join("store.db");
    let keys = Keys::generate();
    let primary = SecretKey::generate();
    let secondary = SecretKey::generate();
    let peer = peer_id_from_secret(&secondary);
    let now = Timestamp::now().as_secs();
    let first = roster(&keys, &[&primary, &secondary], &[], now - 2);
    let account = first.account();
    let local = LocalIdentity::new(account, peer.clone(), Role::Linked(first.json())).unwrap();
    let mut repo = Repository::create(&path, &local).unwrap();
    let withdrawn = roster(&keys, &[&primary], &[peer], now);
    let evidence =
        crate::network::discovery::evidence::Evidence::parse(account, &withdrawn.json()).unwrap();
    let prior = repo.load().unwrap();
    let recorded = repo.remember(&prior, account, &[evidence]).unwrap();
    assert_eq!(recorded.local, local);
    drop(repo);

    let mut repo = Repository::open(&path).unwrap();
    for revision in [now - 2, now - 1] {
        let stale = test_roster(&keys, &[&primary, &secondary], &[], revision);
        let error = repo.link(&local, stale).unwrap_err();
        assert!(error.to_string().contains("retained discovery evidence"));
        assert_eq!(repo.load().unwrap(), recorded);
    }
}

#[test]
fn sqlite_sidecars_cannot_be_database_names() {
    let dir = directory();
    let original = dir.path().join("store.db");
    Repository::create(&original, &owner()).unwrap();
    for suffix in ["-journal", "-WAL", "-sHm"] {
        let alias = dir.path().join(format!("store.db{suffix}"));
        assert!(Repository::create(&alias, &owner()).is_err());
        fs::rename(&original, &alias).unwrap();
        assert!(Repository::open(&alias).is_err());
        fs::rename(&alias, &original).unwrap();
    }
    Repository::open(&original).unwrap();
}

#[test]
fn private_creation_and_reopen_enforce_sqlite_policy() {
    let dir = directory();
    let path = dir.path().join("store.db");
    let local = owner();
    assert!(Repository::open(&path).is_err());
    assert!(!path.exists());
    for name in [":memory:", "file:alternate.db"] {
        assert!(Repository::create(&dir.path().join(name), &local).is_err());
    }
    for create in [true, false] {
        let repo = if create {
            Repository::create(&path, &local).unwrap()
        } else {
            Repository::open(&path).unwrap()
        };
        let db = repo.connection.as_ref().unwrap();
        let integer = |sql| db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
        assert_eq!(integer("PRAGMA user_version"), 5);
        assert_eq!(
            integer("SELECT count(*) FROM publication WHERE kind IN (0,32187) AND generation=0"),
            2
        );
        assert_eq!(integer("PRAGMA foreign_keys"), 1);
        assert_eq!(integer("PRAGMA synchronous"), 3);
        assert_eq!(integer("PRAGMA busy_timeout"), 0);
        assert_eq!(
            integer(
                "SELECT count(*) FROM pragma_table_list WHERE name IN ('local', 'approvals', 'grants','contacts','counters') AND strict = 1"
            ),
            5
        );
        let journal: String = db
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .unwrap();
        assert_eq!(journal, "delete");
        let orphan = db
            .execute(
                "INSERT INTO grants(peer,id,contact) VALUES (?1,1,1)",
                [peer().as_str()],
            )
            .unwrap_err();
        assert_eq!(
            orphan.sqlite_error_code(),
            Some(ErrorCode::ConstraintViolation)
        );
    }
    assert!(Repository::create(&path, &owner()).is_err());
    assert_eq!(
        Repository::open(&path).unwrap().load().unwrap().local,
        local
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn insecure_paths_are_rejected_without_writing_through_links() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = directory();
    let path = dir.path().join("store.db");
    Repository::create(&path, &owner()).unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let alias = dir.path().join("alias.db");
    symlink(&path, &alias).unwrap();
    assert!(Repository::open(&alias).is_err());
    assert!(Repository::create(&alias, &owner()).is_err());
    let hard = dir.path().join("hard.db");
    fs::hard_link(&path, &hard).unwrap();
    assert!(Repository::open(&path).is_err());
    fs::remove_file(hard).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(Repository::open(&path).is_err());
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(Repository::create(&dir.path().join("unsafe.db"), &owner()).is_err());
}

#[test]
fn invalid_files_are_neither_repaired_nor_replaced() {
    let dir = directory();
    let path = dir.path().join("store.db");
    let reject = || {
        let before = fs::read(&path).unwrap();
        assert!(Repository::open(&path).is_err());
        assert!(Repository::create(&path, &owner()).is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
    };
    for sql in [
        "PRAGMA user_version=0",
        "PRAGMA user_version=99",
        "ALTER TABLE grants ADD COLUMN unexpected TEXT",
        "DELETE FROM local",
    ] {
        Repository::create(&path, &owner()).unwrap();
        Connection::open(&path).unwrap().execute_batch(sql).unwrap();
        reject();
        fs::remove_file(&path).unwrap();
    }
    Repository::create(&path, &owner()).unwrap();
    let mut bytes = fs::read(&path).unwrap();
    bytes.truncate(bytes.len() / 2);
    for invalid in [bytes, b"garbage".to_vec(), Vec::new()] {
        fs::write(&path, invalid).unwrap();
        reject();
    }
}

const CHILD_MARKER: &str = "sqlite";

fn child_database() -> Option<&'static Path> {
    let payload = test_process::payload()?;
    assert_eq!(payload, CHILD_MARKER);
    Some(Path::new("./store.db"))
}

fn run_child(dir: &TempDir, expected_code: i32) {
    let result = test_process::spawn(dir.path(), CHILD_MARKER)
        .wait()
        .unwrap();
    assert_eq!(result.code(), Some(expected_code));
}

#[test]
fn interrupted_initial_transaction_cannot_be_adopted() {
    const INTERRUPTED: i32 = 72;
    if let Some(path) = child_database() {
        let db = schema::connect(path, schema::Access::Create).unwrap();
        db.execute_batch("BEGIN IMMEDIATE").unwrap();
        schema::install(&db, &owner()).unwrap();
        db.cache_flush().unwrap();
        // Leave the rollback journal in place without running Rust destructors.
        std::process::exit(INTERRUPTED);
    }
    let dir = directory();
    let path = dir.path().join("store.db");
    run_child(&dir, INTERRUPTED);
    assert!(dir.path().join("store.db-journal").is_file());
    assert!(Repository::open(&path).is_err());
    assert!(Repository::create(&path, &owner()).is_err());
}

#[test]
fn public_roles_round_trip_and_pending_history_is_forbidden() {
    let dir = directory();
    let primary = SecretKey::generate();
    let secondary = SecretKey::generate();
    let event = roster(&Keys::generate(), &[&primary, &secondary], &[peer()], 8);
    let another_account = account();
    let account = event.account();
    let request = Request::create(account, &secondary).unwrap();
    let linked = peer_id_from_secret(&secondary);
    for (name, device, role) in [
        ("owner", event.primary(), Role::Owner(Some(event.json()))),
        ("linked", &linked, Role::Linked(event.json())),
        ("pending", &linked, Role::Pending(request.clone())),
    ] {
        let path = dir.path().join(name);
        let local = LocalIdentity::new(account, device.clone(), role).unwrap();
        Repository::create(&path, &local).unwrap();
        let mut repo = Repository::open(&path).unwrap();
        let snapshot = repo.load().unwrap();
        assert_eq!(snapshot.local, local);
        assert!(snapshot.devices.is_empty() && snapshot.approvals.is_empty());
        if name == "pending" {
            let other = roster(&Keys::generate(), &[&SecretKey::generate()], &[], 10);
            assert!(repo.add_device(&peer()).is_err());
            assert!(approve(&mut repo, &other).is_err());
            assert_eq!(repo.load().unwrap(), snapshot);
            Connection::open(&path)
                .unwrap()
                .execute(
                    "INSERT INTO approvals(account,event) VALUES (?1,?2)",
                    [other.account().npub(), other.json()],
                )
                .unwrap();
        } else {
            Connection::open(&path)
                .unwrap()
                .execute("UPDATE local SET peer = ?1", [peer().as_str()])
                .unwrap();
        }
        assert!(Repository::open(&path).is_err());
    }
    for role in [Role::Linked(event.json()), Role::Pending(request.clone())] {
        assert!(LocalIdentity::new(another_account, linked.clone(), role.clone()).is_err());
        assert!(LocalIdentity::new(account, event.primary().clone(), role).is_err());
    }
    assert!(LocalIdentity::new(account, linked.clone(), Role::Owner(Some(event.json()))).is_err());
    assert!(LocalIdentity::new(account, linked, Role::Pending(format!("{request}\n"))).is_err());
}

#[test]
fn removals_replay_and_signed_withdrawals_survive_restart() {
    let dir = directory();
    let path = dir.path().join("store.db");
    let mut repo = Repository::create(&path, &owner()).unwrap();
    let raw = peer();
    repo.add_device(&raw).unwrap();
    let keys = Keys::generate();
    let a = SecretKey::generate();
    let b = SecretKey::generate();
    let secondary = peer_id_from_secret(&b);
    let devices = [&a, &b];
    let original = roster(&keys, &devices, &[], 10);
    approve(&mut repo, &original).unwrap();
    let initial = repo.load().unwrap();
    repo.remove(&initial, &secondary).unwrap();
    let check = |event: &VerifiedInvitation, active: &[PeerId]| {
        let snapshot = Repository::open(&path).unwrap().load().unwrap();
        assert_eq!(snapshot.devices, std::slice::from_ref(&raw));
        assert_eq!(snapshot.approvals.len(), 1);
        let stored = &snapshot.approvals[0];
        assert_eq!(stored.account(), event.account());
        assert_eq!(stored.event(), event.json());
        assert_eq!(stored.revision(), event.revision());
        assert_eq!(stored.revoked(), event.revoked());
        assert_eq!(stored.active(), active);
    };
    check(&original, std::slice::from_ref(original.primary()));
    assert!(approve(&mut repo, &original).is_err());
    let partial = repo.load().unwrap();
    repo.remove(&partial, original.primary()).unwrap();
    for invalid in [
        &original,
        &roster(&keys, &devices, &[], 9),
        &roster(&keys, &[&a, &b, &SecretKey::generate()], &[], 10),
    ] {
        assert!(approve(&mut repo, invalid).is_err());
    }
    check(&original, &[]);
    let restored = roster(&keys, &devices, &[], 11);
    assert!(
        repo.accept_with_clock(
            restored
                .clone()
                .confirm(restored.account(), Timestamp::from_secs(100))
                .unwrap(),
            || Timestamp::from_secs(restored.expires_at()),
            |_, _| panic!("expired event must fail before output")
        )
        .is_err()
    );
    check(&original, &[]);
    approve(&mut repo, &restored).unwrap();
    check(&restored, restored.peers());
    let withdrawn = roster(&keys, &[&a], std::slice::from_ref(&secondary), 12);
    approve(&mut repo, &withdrawn).unwrap();
    check(&withdrawn, withdrawn.peers());
    for invalid in [
        roster(&keys, &[&SecretKey::generate()], withdrawn.revoked(), 13),
        roster(&keys, &[&a], &[], 13),
        roster(&keys, &devices, &[], 13),
    ] {
        assert!(approve(&mut repo, &invalid).is_err());
    }
    check(&withdrawn, withdrawn.peers());
}

#[test]
fn active_ownership_and_self_checks_roll_back_conflicting_upgrades() {
    let dir = directory();
    let path = dir.path().join("store.db");
    let local_key = Keys::generate();
    let local_device = SecretKey::generate();
    let local = roster(&local_key, &[&local_device], &[], 1);
    let identity =
        LocalIdentity::new(local.account(), local.primary().clone(), Role::Owner(None)).unwrap();
    let mut repo = Repository::create(&path, &identity).unwrap();
    let keys = Keys::generate();
    let primary = SecretKey::generate();
    let other = SecretKey::generate();
    let raw = peer_id_from_secret(&other);
    repo.add_device(&raw).unwrap();
    let event = roster(&keys, &[&primary], &[], 1);
    approve(&mut repo, &event).unwrap();
    let before = repo.load().unwrap();
    for invalid in [
        local.primary(),
        event.primary(),
        &raw,
        &PeerId::from_canonical(raw.as_str().to_ascii_uppercase()),
    ] {
        assert!(repo.add_device(invalid).is_err());
    }
    for invalid in [
        roster(&local_key, &[&SecretKey::generate()], &[], 2),
        roster(&Keys::generate(), &[&local_device], &[], 2),
        roster(&Keys::generate(), &[&primary], &[], 2),
    ] {
        assert!(approve(&mut repo, &invalid).is_err());
    }
    let upgraded = roster(&keys, &[&primary, &other], &[], 2);
    let start = repo.connection.as_ref().unwrap().total_changes();
    let error = approve(&mut repo, &upgraded).unwrap_err();
    assert!(error.to_string().contains("device-only contact"));
    assert_eq!(repo.connection.as_ref().unwrap().total_changes(), start);
    assert_eq!(Repository::open(&path).unwrap().load().unwrap(), before);
}

#[test]
fn invalid_proof_rejects_the_whole_read_and_blocks_edits_without_echoing_content() {
    let dir = directory();
    let path = dir.path().join("store.db");
    let mut repo = Repository::create(&path, &owner()).unwrap();
    repo.add_device(&peer()).unwrap();
    let keys = Keys::generate();
    let device = SecretKey::generate();
    let event = roster(&keys, &[&device], &[], 10);
    approve(&mut repo, &event).unwrap();
    let mut forged = event.event().clone();
    let other = roster(&Keys::generate(), &[&device], &[], 10);
    // Valid account signature over consent that belongs to a different account.
    let wrong_consent = EventBuilder::new(KIND, &other.event().content)
        .tag(Tag::identifier(IDENTIFIER))
        .custom_created_at(forged.created_at)
        .finalize(&keys)
        .unwrap();
    wrong_consent.verify().unwrap();
    forged.sig = wrong_consent.sig;
    let db = Connection::open(&path).unwrap();
    for invalid in [
        serde_json::to_string(&forged).unwrap(),
        serde_json::to_string(&wrong_consent).unwrap(),
        format!("{}\n", event.json()),
        "X".repeat(MAX_EVENT_BYTES + 1),
    ] {
        db.execute("UPDATE approvals SET event=?1", [&invalid])
            .unwrap();
        let error = repo.load().unwrap_err();
        let diagnostic = format!("{error:#}");
        assert!(!diagnostic.contains(&invalid));
        assert!(!diagnostic.contains("consent\\\""));
        assert!(repo.add_device(&peer()).is_err());
        assert!(Repository::open(&path).is_err());
    }
    db.execute("UPDATE approvals SET event=?1", [event.json()])
        .unwrap();
    assert_eq!(repo.load().unwrap().devices.len(), 1);
}

#[test]
fn forged_grants_and_noncanonical_ids_fail_closed() {
    let dir = directory();
    let path = dir.path().join("store.db");
    let mut repo = Repository::create(&path, &owner()).unwrap();
    let withdrawn = peer();
    let event = roster(
        &Keys::generate(),
        &[&SecretKey::generate()],
        std::slice::from_ref(&withdrawn),
        10,
    );
    approve(&mut repo, &event).unwrap();
    let valid = repo.load().unwrap();
    let db = Connection::open(&path).unwrap();
    db.execute_batch("PRAGMA foreign_keys = OFF; UPDATE counters SET grant=2")
        .unwrap();
    for (device, owner) in [
        (withdrawn, 1),
        (peer(), 1),
        (peer(), 2),
        (
            PeerId::from_canonical(format!(" {} ", event.primary().as_str())),
            1,
        ),
    ] {
        db.execute(
            "INSERT INTO grants(peer,id,contact) VALUES (?1,2,?2)",
            (device.as_str(), owner),
        )
        .unwrap();
        assert!(Repository::open(&path).is_err());
        assert!(repo.remove(&valid, event.primary()).is_err());
        db.execute("DELETE FROM grants WHERE peer=?1", [device.as_str()])
            .unwrap();
    }
    assert_eq!(repo.load().unwrap().approvals[0].active(), event.peers());
}

#[test]
fn failed_read_commit_cannot_supply_a_write_proposal() {
    let dir = directory();
    let mut repo = Repository::create(&dir.path().join("store.db"), &owner()).unwrap();
    let error = repo
        .transaction(super::Access::Read, |db| {
            let observed = super::snapshot::read(db)?;
            // Force COMMIT to fail after the read returned a complete snapshot.
            db.execute_batch("ROLLBACK")?;
            Ok(observed)
        })
        .unwrap_err();
    assert!(error.downcast_ref::<rusqlite::Error>().is_some());
    assert!(error.downcast_ref::<super::UncertainCommit>().is_none());
    assert!(repo.load().is_err());
}

#[test]
fn blocked_commit_invalidates_writer_until_verified_reopen() {
    let dir = directory();
    let path = dir.path().join("store.db");
    let mut repo = Repository::create(&path, &owner()).unwrap();
    let event = roster(&Keys::generate(), &[&SecretKey::generate()], &[], 10);
    approve(&mut repo, &event).unwrap();
    let before = repo.load().unwrap();
    // A shared reader permits BEGIN IMMEDIATE and writes but prevents the
    // exclusive lock required to commit in DELETE journal mode.
    let reader = Connection::open(&path).unwrap();
    reader
        .execute_batch("BEGIN; SELECT peer FROM grants")
        .unwrap();
    let error = repo.remove(&before, event.primary()).unwrap_err();
    let proposal = &error
        .downcast_ref::<super::UncertainCommit>()
        .unwrap()
        .proposed;
    assert!(proposal.owner(event.primary()).is_none());
    assert!(format!("{error:#}").contains("commit"), "{error:#}");
    assert!(repo.load().is_err());
    reader.execute_batch("ROLLBACK").unwrap();
    let mut reopened = Repository::open(&path).unwrap();
    assert_eq!(reopened.load().unwrap(), before);
    reopened.remove(&before, event.primary()).unwrap();
    let expected = reopened.load().unwrap();
    assert!(expected.approvals[0].active().is_empty());
    assert_eq!(expected.approvals[0].event(), event.json());
    assert_eq!(Repository::open(&path).unwrap().load().unwrap(), expected);
}

#[test]
fn competing_process_must_retry_explicitly_and_stale_edits_preserve_removal() {
    const BUSY: i32 = 73;
    const REMOVED: i32 = 74;
    if let Some(path) = child_database() {
        let mut repo = Repository::open(path).unwrap();
        let snapshot = repo.load().unwrap();
        match repo.remove(&snapshot, &snapshot.approvals[0].active()[0]) {
            Ok(()) => std::process::exit(REMOVED),
            Err(error) => {
                let sqlite = error.downcast_ref::<rusqlite::Error>().unwrap();
                assert_eq!(sqlite.sqlite_error_code(), Some(ErrorCode::DatabaseBusy));
                assert!(error.chain().count() > 1);
                std::process::exit(BUSY);
            }
        }
    }
    let dir = directory();
    let path = dir.path().join("store.db");
    let mut repo = Repository::create(&path, &owner()).unwrap();
    let keys = Keys::generate();
    let primary = SecretKey::generate();
    let first = roster(&keys, &[&primary], &[], 10);
    approve(&mut repo, &first).unwrap();
    let mut stale = Repository::open(&path).unwrap();
    let before = stale.load().unwrap();
    let writer = repo.connection.as_ref().unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    run_child(&dir, BUSY);
    writer.execute_batch("ROLLBACK").unwrap();
    assert_eq!(repo.load().unwrap(), before);
    let newer = roster(&keys, &[&primary], &[], 11);
    let now = Timestamp::from_secs(100);
    assert!(
        stale
            .accept_with_clock(
                newer.clone().confirm(newer.account(), now).unwrap(),
                || now,
                |_, _| {
                    run_child(&dir, REMOVED);
                    Ok(())
                }
            )
            .is_err()
    );
    assert!(approve(&mut stale, &first).is_err());
    assert!(repo.load().unwrap().approvals[0].active().is_empty());
    repo.add_device(first.primary()).unwrap();
    assert!(stale.remove(&before, first.primary()).is_err());
    let reassigned = repo.load().unwrap();
    repo.remove(&reassigned, first.primary()).unwrap();
    approve(&mut repo, &newer).unwrap();
    run_child(&dir, REMOVED);
    let unrelated = peer();
    stale.add_device(&unrelated).unwrap();
    assert!(approve(&mut stale, &first).is_err());
    let snapshot = Repository::open(&path).unwrap().load().unwrap();
    assert_eq!(snapshot.devices, vec![unrelated]);
    assert_eq!(snapshot.approvals[0].event(), newer.json());
    assert!(snapshot.approvals[0].active().is_empty());
}

#[test]
fn restoration_notices_and_expiry_are_checked_before_granting() {
    use std::cell::Cell;
    let dir = directory();
    let path = dir.path().join("store.db");
    let mut repo = Repository::create(&path, &owner()).unwrap();
    let owner = Keys::generate();
    let primary = SecretKey::generate();
    let secondary = SecretKey::generate();
    let devices = [&primary, &secondary];
    let first = roster(&owner, &devices, &[], 10);
    approve(&mut repo, &first).unwrap();
    let initial = repo.load().unwrap();
    let secondary_grant = initial.owner(&first.peers()[1]).unwrap();
    let partial = repo
        .apply(&initial, Edit::Remove(secondary_grant.id))
        .unwrap();
    assert!(
        repo.apply(&initial, Edit::RemoveContact(secondary_grant.contact))
            .is_err()
    );
    assert!(
        repo.apply(&partial, Edit::Remove(secondary_grant.id))
            .is_err()
    );
    assert!(
        repo.apply(&partial, Edit::Add(first.primary().clone()))
            .is_err()
    );
    let next = roster(&owner, &devices, &[], 11);
    let valid = Timestamp::from_secs(12);
    let expiry = Timestamp::from_secs(next.expires_at());
    let invitation = || next.clone().confirm(next.account(), valid).unwrap();
    for expired_before_report in [true, false] {
        let now = Cell::new(if expired_before_report { expiry } else { valid });
        let result = repo.accept_with_clock(
            invitation(),
            || now.get(),
            |updated, restored| {
                assert!(!expired_before_report);
                assert_eq!(updated, &next);
                assert_eq!(restored, &first.peers()[1..]);
                now.set(expiry);
                Ok(())
            },
        );
        assert!(result.unwrap_err().to_string().contains("expired"));
    }
    let failure = repo.accept_with_clock(
        invitation(),
        || valid,
        |_, _| anyhow::bail!("approval output failed"),
    );
    assert_eq!(failure.unwrap_err().to_string(), "approval output failed");
    assert_eq!(Repository::open(&path).unwrap().load().unwrap(), partial);
    repo.accept_with_clock(invitation(), || valid, |_, _| Ok(()))
        .unwrap();
    let restored = repo.load().unwrap();
    assert_eq!(
        restored.approvals[0].active(),
        initial.approvals[0].active()
    );
    assert_eq!(
        restored.approvals[0].account(),
        initial.approvals[0].account()
    );
    assert!(
        restored
            .grants()
            .map(|(p, _)| p)
            .eq(initial.grants().map(|(p, _)| p))
    );
}
