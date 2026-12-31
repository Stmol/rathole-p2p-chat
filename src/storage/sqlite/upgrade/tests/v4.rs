use super::*;
use crate::domain::{account_profile::Outcome, contact::Alias};

fn named_friend(repo: &mut Repository) -> Snapshot {
    let current = with_friend(repo);
    repo.set_display_name(&current, Alias::new("My local name".into()).unwrap())
        .unwrap()
}

fn approved(path: &Path) -> Snapshot {
    let mut repo = Repository::create(path, &owner()).unwrap();
    let current = named_friend(&mut repo);
    let current = with_consent(&mut repo, &current);
    drop(repo);
    restore_v4(path, &current);
    current
}

#[test]
fn owner_preserves_mixed_outcomes_and_recovers_both_sides_of_commit() {
    check_profile_upgrade(approved, schema::V4_VERSION);
}

#[test]
fn each_role_preserves_ownership_without_authorising_publication() {
    for local in roles() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store.db");
        let expected = {
            let _lock = ProfileLock::acquire(dir.path()).unwrap();
            let mut repo = Repository::create(&path, &local).unwrap();
            let current = match local.role() {
                Role::Pending(_) => repo.load().unwrap(),
                Role::Linked(_) => named_friend(&mut repo),
                Role::Owner(_) => {
                    let current = named_friend(&mut repo);
                    let current = with_consent(&mut repo, &current);
                    repo.revoke_publication(&current, Roster).unwrap()
                }
            };
            drop(repo);
            restore_v4(&path, &current);
            current
        };
        let actual = upgrade(dir.path(), &local).unwrap().load().unwrap();
        assert_eq!(actual, expected);
        assert_eq!(actual.profiles, Default::default());
        assert!(actual.discovery.publication(Roster).is_none());
        assert!(
            actual
                .discovery
                .publication(discovery::Kind::Metadata)
                .is_none()
        );
        for (peer, grant) in expected.grants() {
            assert_eq!(actual.owner(peer), Some(grant));
        }
        let db = connect(&path).unwrap();
        let generation: i64 = db
            .query_row(
                "SELECT generation FROM publication WHERE kind=?1",
                [Roster as u16],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            generation,
            i64::from(matches!(local.role(), Role::Owner(_)))
        );
        assert_eq!(Repository::open(&path).unwrap().load().unwrap(), expected);
    }
}

#[test]
fn abrupt_exit_rolls_back_before_retry_and_keeps_retry_times() {
    if let Some(payload) = test_process::payload() {
        assert_eq!(payload, "crash");
        let dir = std::env::current_dir().unwrap();
        let local = snapshot::read_v4(&connect(&dir.join("store.db")).unwrap())
            .unwrap()
            .local;
        FAILURE.set(Some("crash"));
        upgrade(&dir, &local).unwrap();
        panic!("child missed interruption");
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.db");
    let expected = {
        let _lock = ProfileLock::acquire(dir.path()).unwrap();
        approved(&path)
    };
    let mut child = test_process::spawn(dir.path(), "crash");
    assert_eq!(child.wait().unwrap().code(), Some(76));
    assert!(dir.path().join("store.db-journal").exists());
    assert_eq!(
        snapshot::read_v4(&connect(&path).unwrap()).unwrap(),
        expected
    );
    let upgraded = upgrade(dir.path(), &expected.local)
        .unwrap()
        .load()
        .unwrap();
    assert_eq!(upgraded, expected);
    let job = upgraded.discovery.publication(Roster).unwrap();
    assert!(job.retry);
    let attempts = job
        .targets
        .iter()
        .map(|target| {
            (
                target.outcome,
                target.enabled,
                target.attempt,
                target.due(job.retry).map(|time| time.as_secs()),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        attempts,
        [
            (Outcome::Accepted, true, 1, None),
            (Outcome::Unconfirmed, true, 1, Some(107)),
            (Outcome::Interrupted, true, 1, Some(105)),
            (Outcome::Queued, false, 0, None)
        ]
    );
}

#[test]
fn invalid_legacy_receipts_and_manifest_stop_before_credential_check() {
    for sql in [
        "UPDATE publication SET scope=zeroblob(32)",
        "UPDATE publication_targets SET acknowledgement=zeroblob(32) WHERE outcome='accepted'",
        "UPDATE publication_targets SET checksum=zeroblob(32) WHERE outcome='unconfirmed'",
        "ALTER TABLE publication ADD COLUMN extra TEXT",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let profile = ProfileLock::acquire(dir.path()).unwrap();
        let guard = IdentityLock::acquire(dir.path()).unwrap();
        let path = dir.path().join("store.db");
        approved(&path);
        connect(&path).unwrap().execute(sql, []).unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(
            adopted(&path, &profile, &guard, |_| panic!(
                "corrupt v4 reached credentials"
            ))
            .is_err()
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}

#[test]
fn changed_name_during_credential_check_stops_v4_rewrite() {
    let dir = tempfile::tempdir().unwrap();
    let profile = ProfileLock::acquire(dir.path()).unwrap();
    let guard = IdentityLock::acquire(dir.path()).unwrap();
    let path = dir.path().join("store.db");
    let mut original = approved(&path);
    let result = adopted(&path, &profile, &guard, |_| {
        connect(&path)?.execute("UPDATE local SET display_name='Changed'", [])?;
        Ok(())
    });
    assert!(format!("{:#}", result.err().unwrap()).contains("decisions changed before upgrade"));
    original.display_name = Some(Alias::new("Changed".into()).unwrap());
    assert_eq!(
        snapshot::read_v4(&connect(&path).unwrap()).unwrap(),
        original
    );
}
