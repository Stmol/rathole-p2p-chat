use super::*;
use crate::{invitation::test_roster, storage::sqlite::LocalIdentity};
use nostr::{
    event::{EventBuilder, FinalizeEvent},
    key::Keys,
};

fn at(seconds: u64) -> Timestamp {
    Timestamp::from_secs(seconds)
}

impl Repository {
    pub(in crate::storage::sqlite) fn reserve(
        &mut self,
        snapshot: &Snapshot,
        kind: Kind,
        relay: &Relay,
        now: Timestamp,
    ) -> anyhow::Result<Snapshot> {
        self.reserve_round(snapshot, &[(kind, relay.clone())], now)
    }
}

fn approved(path: &std::path::Path) -> (Repository, Snapshot, [Relay; 2]) {
    let _lock = crate::storage::ProfileLock::acquire(path.parent().unwrap()).unwrap();
    let owner = Keys::generate();
    let device = iroh::SecretKey::generate();
    let roster = test_roster(&owner, &[&device], &[], 100)
        .into_verified(at(100))
        .unwrap();
    let local = LocalIdentity::new(
        roster.account(),
        roster.primary().clone(),
        Role::Owner(Some(roster.json())),
    )
    .unwrap();
    let mut repo = Repository::create(path, &local).unwrap();
    let current = repo.load().unwrap();
    let relays = [
        Relay::saved("wss://a.example/").unwrap(),
        Relay::saved("wss://b.example/").unwrap(),
    ];
    let current = repo
        .approve_publication(
            &current,
            Kind::Roster,
            &roster.json(),
            &relays,
            true,
            at(100),
        )
        .unwrap();
    let profile = EventBuilder::new(nostr::event::Kind::Metadata, r#"{"display_name":"Shared"}"#)
        .custom_created_at(at(99))
        .finalize(&owner)
        .unwrap();
    let json = serde_json::to_string(&profile).unwrap();
    let state = repo
        .approve_publication(&current, Kind::Metadata, &json, &relays, true, at(100))
        .unwrap();
    assert!(!format!("{state:?}").contains("Shared"));
    (repo, state, relays)
}

fn job(state: &Snapshot, kind: Kind) -> &Publication {
    state.discovery.publication(kind).unwrap()
}

#[test]
fn a_round_commits_both_kinds_together_or_consumes_no_attempts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.db");
    let (mut repo, state, [a, b]) = approved(&path);
    let invalid = [
        (Kind::Roster, a.clone()),
        (
            Kind::Metadata,
            Relay::saved("wss://unapproved.example/").unwrap(),
        ),
    ];
    assert!(repo.reserve_round(&state, &invalid, at(100)).is_err());
    assert_eq!(repo.load().unwrap(), state);
    let round = [
        (Kind::Roster, a.clone()),
        (Kind::Metadata, a),
        (Kind::Roster, b.clone()),
        (Kind::Metadata, b),
    ];
    let saved = repo.reserve_round(&state, &round, at(100)).unwrap();
    for (kind, relay) in round {
        assert!(job(&saved, kind).reservation(&relay).is_ok());
    }
    assert_eq!(Repository::open(&path).unwrap().load().unwrap(), saved);
}

#[test]
fn shared_relay_receipts_survive_restart_and_independent_withdrawal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.db");
    let (mut repo, current, [a, b]) = approved(&path);
    let roster = repo.reserve(&current, Kind::Roster, &a, at(100)).unwrap();
    let roster_reservation = job(&roster, Kind::Roster).reservation(&a).unwrap();
    let both = repo.reserve(&roster, Kind::Metadata, &a, at(100)).unwrap();
    let profile = job(&both, Kind::Metadata).reservation(&a).unwrap();
    assert!(job(&both, Kind::Roster).pending(&profile).is_err());
    let partial = repo
        .finish_attempt(&both, &profile, Outcome::Accepted, at(100))
        .unwrap();
    assert!(
        repo.finish_attempt(&partial, &profile, Outcome::Accepted, at(100))
            .is_err()
    );
    let interrupted = repo.reserve(&partial, Kind::Metadata, &b, at(100)).unwrap();
    drop(repo);
    let mut repo = Repository::open(&path).unwrap();
    let current = repo.load().unwrap();
    assert_eq!(interrupted, current);
    let old = job(&current, Kind::Metadata).reservation(&b).unwrap();
    let retry = repo.reserve(&current, Kind::Metadata, &b, at(105)).unwrap();
    assert!(
        repo.finish_attempt(&retry, &old, Outcome::Accepted, at(105))
            .is_err()
    );
    let receipt = job(&retry, Kind::Metadata).reservation(&b).unwrap();
    let retained = repo.revoke_publication(&retry, Kind::Roster).unwrap();
    assert!(
        repo.finish_attempt(&retained, &roster_reservation, Outcome::Accepted, at(105))
            .is_err()
    );
    assert_eq!(job(&retained, Kind::Metadata), job(&retry, Kind::Metadata));
    let event = &job(&retained, Kind::Metadata).event;
    let replaced = repo
        .approve_publication(
            &retained,
            Kind::Metadata,
            event,
            &[b.clone(), a],
            true,
            at(105),
        )
        .unwrap();
    let reserved = repo
        .reserve(&replaced, Kind::Metadata, &b, at(105))
        .unwrap();
    assert!(
        repo.finish_attempt(&reserved, &receipt, Outcome::Accepted, at(105))
            .is_err()
    );
    let cleared = repo.revoke_publication(&reserved, Kind::Metadata).unwrap();
    drop(repo);
    assert_eq!(Repository::open(&path).unwrap().load().unwrap(), cleared);
}

#[test]
fn inconsistent_approvals_and_targets_block_reopening() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.db");
    let (mut repo, current, [a, _]) = approved(&path);
    let mut state = current;
    for kind in KINDS {
        let next = repo.reserve(&state, kind, &a, at(100)).unwrap();
        let reservation = job(&next, kind).reservation(&a).unwrap();
        state = repo
            .finish_attempt(&next, &reservation, Outcome::Accepted, at(100))
            .unwrap();
    }
    drop(repo);
    let db = Connection::open(&path).unwrap();
    db.execute_batch("PRAGMA foreign_keys=OFF").unwrap();
    for sql in [
        "DELETE FROM publication WHERE kind=0",
        "UPDATE publication SET generation=0 WHERE kind=0",
        "UPDATE publication SET event_id='wrong' WHERE kind=0",
        "UPDATE publication SET event=(SELECT event FROM publication WHERE kind=32187) WHERE kind=0",
        "UPDATE publication SET scope=NULL WHERE kind=0",
        "UPDATE publication SET retry=0 WHERE kind=0",
        "UPDATE publication_targets SET generation=2 WHERE kind=0",
        "UPDATE publication_targets SET event_id='wrong' WHERE kind=0",
        "UPDATE publication_targets SET kind=1 WHERE kind=0",
        "UPDATE publication_targets SET acknowledgement=(SELECT acknowledgement FROM publication_targets WHERE kind=32187 AND outcome='accepted') WHERE kind=0 AND outcome='accepted'",
        "DELETE FROM publication_targets WHERE kind=0 AND outcome='queued'",
    ] {
        db.execute_batch("SAVEPOINT damage").unwrap();
        assert_ne!(db.execute(sql, []).unwrap(), 0);
        assert!(super::super::snapshot::read(&db).is_err(), "{sql}");
        db.execute_batch("ROLLBACK TO damage; RELEASE damage")
            .unwrap();
    }
    assert_eq!(Repository::open(&path).unwrap().load().unwrap(), state);
}

#[test]
fn generation_exhaustion_and_obsolete_events_never_replace_consent() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.db");
    let (mut repo, state, relays) = approved(&path);
    let roster = &job(&state, Kind::Roster).event;
    let metadata = &job(&state, Kind::Metadata).event;
    assert!(
        repo.approve_publication(&state, Kind::Metadata, roster, &relays, true, at(100))
            .is_err()
    );
    assert!(
        repo.approve_publication(&state, Kind::Roster, metadata, &relays, true, at(100))
            .is_err()
    );
    assert!(
        repo.reserve(&state, Kind::Metadata, &relays[0], at(98))
            .is_err()
    );
    assert!(
        repo.reserve(&state, Kind::Roster, &relays[0], at(1_000_000))
            .is_err()
    );
    let revoked = repo.revoke_publication(&state, Kind::Metadata).unwrap();
    assert_eq!(job(&revoked, Kind::Roster), job(&state, Kind::Roster));
    let db = Connection::open(&path).unwrap();
    db.execute(
        "UPDATE publication SET generation=?1 WHERE kind=0",
        [i64::MAX],
    )
    .unwrap();
    let last = repo.load().unwrap();
    assert!(
        repo.approve_publication(&last, Kind::Metadata, metadata, &relays, true, at(100))
            .is_err()
    );
    assert_eq!(repo.load().unwrap(), last);
}

#[test]
fn hints_and_private_routes_never_replace_durable_destinations() {
    use crate::domain::nostr::RelayHint;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.db");
    let (mut repo, state, [a, b]) = approved(&path);
    let hint = RelayHint::parse(a.as_str()).unwrap().relay().clone();
    let routed = Relay::parse("wss://relay.example/private?token=redacted").unwrap();
    for relays in [
        vec![hint.clone()],
        vec![b, hint.clone()],
        vec![a, hint],
        vec![routed],
    ] {
        for kind in KINDS {
            let error = repo
                .approve_publication(
                    &state,
                    kind,
                    &job(&state, kind).event,
                    &relays,
                    true,
                    at(100),
                )
                .unwrap_err();
            assert!(!format!("{error:#}").contains("redacted"));
        }
    }
    drop(repo);
    assert_eq!(Repository::open(&path).unwrap().load().unwrap(), state);
}
