use super::*;
use crate::{
    domain::{contact::ContactKind, identity::AccountId},
    invitation::{request::Request, test_roster},
    network::identity::{generate_secret, peer_id_from_secret},
    storage::{sqlite::Role, test_process},
};
use nostr::{key::Keys, types::Timestamp};
use rusqlite::params;
use std::cell::Cell;

thread_local! {
    static FAILURE:Cell<Option<&'static str>> = const { Cell::new(None) };
}

pub(super) fn interrupt(db: &Connection, phase: &str) -> Result<()> {
    match FAILURE.get() {
        Some("crash") if phase == "rewrite" => {
            db.cache_flush()?;
            std::process::exit(76)
        }
        Some(failure) if failure == phase => {
            FAILURE.set(None);
            anyhow::bail!("injected upgrade failure at {phase}")
        }
        _ => Ok(()),
    }
}

pub(in crate::storage) fn fixture(path: &Path, local: &LocalIdentity) {
    let db = schema::connect(path, schema::Access::Create).unwrap();
    schema::install_v1(&db, local).unwrap();
}

fn owner() -> LocalIdentity {
    let primary = generate_secret();
    let roster = test_roster(&Keys::generate(), &[&primary], &[], 100)
        .into_verified(Timestamp::from_secs(100))
        .unwrap();
    LocalIdentity::new(
        roster.account(),
        roster.primary().clone(),
        Role::Owner(Some(roster.json())),
    )
    .unwrap()
}

fn decisions(path: &Path) {
    let db = connect(path).unwrap();
    let overlapping = generate_secret();
    let independent = peer_id_from_secret(&overlapping);
    let primary = generate_secret();
    let now = Timestamp::from_secs(100);
    let revoked = peer_id_from_secret(&generate_secret());
    let partial = test_roster(
        &Keys::generate(),
        &[&primary, &overlapping],
        &[revoked],
        100,
    )
    .into_verified(now)
    .unwrap();
    let empty = test_roster(&Keys::generate(), &[&generate_secret()], &[], 100)
        .into_verified(now)
        .unwrap();
    for event in [&partial, &empty] {
        assert!(event.check_window(Timestamp::now()).is_err());
        db.execute(
            "INSERT INTO approvals(account,event) VALUES(?1,?2)",
            params![event.account().npub(), event.json()],
        )
        .unwrap();
    }
    db.execute(
        "INSERT INTO grants(peer,account) VALUES(?1,NULL),(?2,?3)",
        params![
            independent.as_str(),
            partial.primary().as_str(),
            partial.account().npub()
        ],
    )
    .unwrap();
}

fn upgrade(dir: &Path, local: &LocalIdentity) -> Result<Repository> {
    let profile = ProfileLock::acquire(dir)?;
    let guard = IdentityLock::acquire(dir)?;
    adopted(&dir.join("store.db"), &profile, &guard, |identity| {
        ensure!(local == identity, "credential mismatch");
        Ok(())
    })
}

#[test]
fn each_role_preserves_history_and_distinct_grants() {
    let device = generate_secret();
    let keys = Keys::generate();
    let id = AccountId::from_public_key(keys.public_key()).unwrap();
    let peer = peer_id_from_secret(&device);
    let roster = test_roster(&keys, &[&generate_secret(), &device], &[], 100)
        .into_verified(Timestamp::from_secs(100))
        .unwrap();
    let linked = LocalIdentity::new(id, peer.clone(), Role::Linked(roster.json())).unwrap();
    let pending = LocalIdentity::new(
        id,
        peer,
        Role::Pending(Request::create(id, &device).unwrap()),
    )
    .unwrap();
    for local in [owner(), linked, pending] {
        let dir = tempfile::tempdir().unwrap();
        let profile = ProfileLock::acquire(dir.path()).unwrap();
        let path = dir.path().join("store.db");
        fixture(&path, &local);
        let clean = matches!(local.role(), Role::Pending(_));
        if !clean {
            decisions(&path);
        }
        let source = projection(&path).unwrap();
        let guard = IdentityLock::acquire(dir.path()).unwrap();
        let mut repo = adopted(&path, &profile, &guard, |identity| {
            assert_eq!(identity, &local);
            Ok(())
        })
        .unwrap();
        let result = repo.load().unwrap();
        assert_eq!(result.projection(), source);
        assert_eq!(result.identities().count(), if clean { 0 } else { 3 });
        assert!(result.identities().all(|contact| contact.alias.is_none()));
        if !clean {
            let device = &source.devices[0];
            let grant = result.owner(device).unwrap();
            assert_eq!(
                result.contact(grant.contact).unwrap().kind,
                ContactKind::Device(device.clone())
            );
            assert_eq!(grant.contact.get(), 3);
            assert_eq!(
                result.grants().map(|(_, g)| g.id.get()).collect::<Vec<_>>(),
                [1, 2]
            );
            for (contact, approval) in result.identities().zip(&source.approvals) {
                assert_eq!(contact.kind, ContactKind::Verified(approval.account()));
            }
        }
        drop(repo);
        assert_eq!(Repository::open(&path).unwrap().load().unwrap(), result);
    }
}

#[test]
fn failed_rewrite_and_ambiguous_commit_reconcile_the_actual_database() {
    for (phase, message) in [
        ("rewrite", "verified intact SQLite v1"),
        ("committed", "verified complete SQLite v3"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let profile = ProfileLock::acquire(dir.path()).unwrap();
        let guard = IdentityLock::acquire(dir.path()).unwrap();
        let path = dir.path().join("store.db");
        fixture(&path, &owner());
        decisions(&path);
        let source = projection(&path).unwrap();
        FAILURE.set(Some(phase));
        let result = adopted(&path, &profile, &guard, |_| Ok(()));
        assert!(format!("{:#}", result.err().unwrap()).contains(message));
        assert_eq!(projection(&path).unwrap(), source);
        assert_eq!(required(&path).unwrap(), phase == "rewrite");
    }
}

fn v2_fixture(path: &Path) -> Snapshot {
    let db = schema::connect(path, schema::Access::Create).unwrap();
    schema::install_v2(&db, &owner()).unwrap();
    let peer = peer_id_from_secret(&generate_secret());
    let signed = test_roster(
        &Keys::generate(),
        &[&generate_secret(), &generate_secret()],
        &[],
        100,
    )
    .into_verified(Timestamp::from_secs(100))
    .unwrap();
    db.execute(
        "INSERT INTO approvals(account,event) VALUES(?1,?2)",
        params![signed.account().npub(), signed.json()],
    )
    .unwrap();
    db.execute(
        "INSERT INTO contacts(id,alias,account) VALUES(7,'Local',NULL),(20,'Team',?1)",
        [signed.account().npub()],
    )
    .unwrap();
    db.execute(
        "INSERT INTO grants(peer,id,contact) VALUES(?1,31,7),(?2,41,20)",
        params![peer.as_str(), signed.primary().as_str()],
    )
    .unwrap();
    db.execute("INSERT INTO counters(id,contact,grant) VALUES(1,27,90)", [])
        .unwrap();
    snapshot::read_v2(&db).unwrap()
}

#[test]
fn v2_upgrade_preserves_aliases_counters_and_partial_grants_without_consent() {
    for phase in [None, Some("rewrite"), Some("committed")] {
        let dir = tempfile::tempdir().unwrap();
        let profile = ProfileLock::acquire(dir.path()).unwrap();
        let guard = IdentityLock::acquire(dir.path()).unwrap();
        let path = dir.path().join("store.db");
        let original = v2_fixture(&path);
        assert_eq!(original.discovery, Default::default());
        FAILURE.set(phase);
        let attempt = || {
            adopted(&path, &profile, &guard, |local| {
                assert_eq!(local, &original.local);
                Ok(())
            })
        };
        let result = attempt();
        match phase {
            None => drop(result.unwrap()),
            Some("rewrite") => {
                assert!(
                    format!("{:#}", result.err().unwrap()).contains("verified intact SQLite v2")
                );
                assert_eq!(
                    snapshot::read_v2(&connect(&path).unwrap()).unwrap(),
                    original
                );
                drop(attempt().unwrap());
            }
            Some(_) => assert!(
                format!("{:#}", result.err().unwrap()).contains("verified complete SQLite v3")
            ),
        }
        assert_eq!(Repository::open(&path).unwrap().load().unwrap(), original);
    }
}

#[test]
fn v2_alias_change_in_credential_window_blocks_upgrade() {
    let dir = tempfile::tempdir().unwrap();
    let profile = ProfileLock::acquire(dir.path()).unwrap();
    let guard = IdentityLock::acquire(dir.path()).unwrap();
    let path = dir.path().join("store.db");
    let original = v2_fixture(&path);
    let result = adopted(&path, &profile, &guard, |_| {
        connect(&path)?.execute("UPDATE contacts SET alias='Renamed' WHERE id=7", [])?;
        Ok(())
    });
    assert!(format!("{:#}", result.err().unwrap()).contains("decisions changed before upgrade"));
    let retained = snapshot::read_v2(&connect(&path).unwrap()).unwrap();
    assert_ne!(retained, original);
    assert_eq!(retained.projection(), original.projection());
}

#[test]
fn crash_leaves_recoverable_v1_and_no_partial_grants() {
    if let Some(payload) = test_process::payload() {
        assert_eq!(payload, "crash");
        FAILURE.set(Some("crash"));
        let dir = std::env::current_dir().unwrap();
        let local = projection(&dir.join("store.db")).unwrap().local;
        upgrade(&dir, &local).unwrap();
        panic!("child missed interruption");
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.db");
    let local = owner();
    {
        let _lock = ProfileLock::acquire(dir.path()).unwrap();
        fixture(&path, &local);
        decisions(&path);
    }
    let source = projection(&path).unwrap();
    let mut child = test_process::spawn(dir.path(), "crash");
    assert_eq!(child.wait().unwrap().code(), Some(76));
    assert!(dir.path().join("store.db-journal").exists());
    assert!(required(&path).unwrap());
    assert_eq!(projection(&path).unwrap(), source);
    let mut repo = upgrade(dir.path(), &local).unwrap();
    assert_eq!(repo.load().unwrap().projection(), source);
}

#[test]
fn invalid_v1_never_rewrites_the_database() {
    for damage in [
        "PRAGMA user_version=9",
        "CREATE INDEX unexpected ON grants(account)",
        "UPDATE local SET proof='invalid'",
        "INSERT INTO grants(peer) SELECT peer FROM local",
        "UPDATE approvals SET event='broken'",
        "UPDATE grants SET account=(SELECT account FROM local) WHERE account IS NULL",
        "",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let profile = ProfileLock::acquire(dir.path()).unwrap();
        let guard = IdentityLock::acquire(dir.path()).unwrap();
        let path = dir.path().join("store.db");
        fixture(&path, &owner());
        decisions(&path);
        Connection::open(&path)
            .unwrap()
            .execute_batch(&format!("PRAGMA foreign_keys=OFF; {damage}"))
            .unwrap();
        let before = std::fs::read(&path).unwrap();
        let result = adopted(&path, &profile, &guard, |_| {
            assert!(damage.is_empty());
            anyhow::bail!("wrong credential")
        });
        assert!(result.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}

#[test]
fn decisions_changed_during_credential_check_are_never_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let profile = ProfileLock::acquire(dir.path()).unwrap();
    let guard = IdentityLock::acquire(dir.path()).unwrap();
    let path = dir.path().join("store.db");
    fixture(&path, &owner());
    decisions(&path);
    let result = adopted(&path, &profile, &guard, |_| {
        connect(&path)?.execute("DELETE FROM grants WHERE account IS NOT NULL", [])?;
        Ok(())
    });
    let error = format!("{:#}", result.err().unwrap());
    assert!(error.contains("decisions changed before upgrade"));
    assert!(required(&path).unwrap());
    assert!(
        projection(&path)
            .unwrap()
            .approvals
            .iter()
            .all(|approval| approval.active().is_empty())
    );
}
