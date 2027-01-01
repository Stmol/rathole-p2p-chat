use super::*;
use crate::{domain::contact::Alias, storage::sqlite::Conversion};

#[test]
fn aliases_and_independent_identity_survive_reordering_but_not_retirement() {
    let dir = directory();
    let path = dir.path().join("store.db");
    let mut repo = Repository::create(&path, &owner()).unwrap();
    let raw = peer();
    repo.add_device(&raw).unwrap();
    let initial = repo.load().unwrap();
    let grant = initial.owner(&raw).unwrap();
    let label = initial.contact(grant.contact).unwrap().label();
    assert_eq!(label, format!("Contact {}", grant.contact.get()));
    let keys = Keys::generate();
    let primary = SecretKey::generate();
    let first = roster(&keys, &[&primary], &[], 10);
    approve(&mut repo, &first).unwrap();
    let mut state = repo.load().unwrap();
    let signed = state.owner(first.primary()).unwrap();
    assert_ne!(signed.contact, grant.contact);
    for id in [grant.contact, signed.contact] {
        state = repo
            .apply(
                &state,
                Edit::Rename(id, Alias::new("Alice".to_owned()).unwrap()),
            )
            .unwrap();
    }
    let next = roster(&keys, &[&primary, &SecretKey::generate()], &[], 11);
    approve(&mut repo, &next).unwrap();
    let renewed = Repository::open(&path).unwrap().load().unwrap();
    assert_eq!(renewed.owner(next.primary()), Some(signed));
    assert_eq!(
        renewed.owner(&next.peers()[1]).unwrap().contact,
        signed.contact
    );
    for id in [grant.contact, signed.contact] {
        assert_eq!(renewed.contact(id).unwrap().label(), "Alice");
    }
    let cleared = repo
        .apply(&renewed, Edit::ClearAlias(grant.contact))
        .unwrap();
    assert_eq!(cleared.contact(grant.contact).unwrap().label(), label);
    assert_eq!(cleared.owner(&raw), Some(grant));
    let removed = repo
        .apply(&cleared, Edit::RemoveContact(grant.contact))
        .unwrap();
    assert!(removed.contact(grant.contact).is_none());
    let readded = repo.apply(&removed, Edit::Add(raw.clone())).unwrap();
    let replacement = readded.owner(&raw).unwrap();
    assert_ne!(replacement.contact, grant.contact);
    assert_ne!(replacement.id, grant.id);
}

#[test]
fn a_to_b_to_a_retains_only_continuous_grants() {
    let dir = directory();
    let path = dir.path().join("store.db");
    let mut repo = Repository::create(&path, &owner()).unwrap();
    let account_a = Keys::generate();
    let primary = SecretKey::generate();
    let shared = SecretKey::generate();
    let endpoint = peer_id_from_secret(&shared);
    let first = roster(&account_a, &[&primary, &shared], &[], 10);
    approve(&mut repo, &first).unwrap();
    let original = repo.load().unwrap();
    let old = original.owner(&endpoint).unwrap();
    let continuous = original.owner(first.primary()).unwrap();
    repo.apply(&original, Edit::Remove(old.id)).unwrap();
    let second = roster(&Keys::generate(), &[&shared], &[], 10);
    approve(&mut repo, &second).unwrap();
    let interim = repo.load().unwrap();
    let other = interim.owner(&endpoint).unwrap();
    assert_ne!(old.contact, other.contact);
    assert_ne!(old.id, other.id);
    repo.apply(&interim, Edit::RemoveContact(other.contact))
        .unwrap();
    let renewed = roster(&account_a, &[&primary, &shared], &[], 11);
    approve(&mut repo, &renewed).unwrap();
    let last = Repository::open(&path).unwrap().load().unwrap();
    let new = last.owner(&endpoint).unwrap();
    assert_eq!(new.contact, old.contact);
    assert_ne!(new.id, old.id);
    assert_ne!(new.id, other.id);
    assert_eq!(last.owner(first.primary()), Some(continuous));
    assert!(
        repo.apply(&original, Edit::RemoveContact(old.contact))
            .is_err()
    );
    assert!(repo.apply(&last, Edit::Remove(old.id)).is_err());
    approve(&mut repo, &renewed).unwrap();
    assert_eq!(repo.load().unwrap(), last);
}

#[test]
fn invalid_relationships_and_counters_block_the_entire_snapshot() {
    let signed = roster(&Keys::generate(), &[&SecretKey::generate()], &[], 10);
    for sql in [
        "UPDATE counters SET contact=1",
        "UPDATE counters SET grant=1",
        "DELETE FROM counters",
        "UPDATE contacts SET alias=char(27)",
        "DELETE FROM grants WHERE contact=2",
        "UPDATE grants SET contact=2 WHERE contact=1",
        "DELETE FROM grants WHERE contact=1; DELETE FROM contacts WHERE id=1",
    ] {
        let dir = directory();
        let path = dir.path().join("store.db");
        let mut repo = Repository::create(&path, &owner()).unwrap();
        approve(&mut repo, &signed).unwrap();
        repo.add_device(&peer()).unwrap();
        let db = Connection::open(&path).unwrap();
        db.execute_batch(sql).unwrap();
        assert!(repo.load().is_err(), "{sql}");
        assert!(Repository::open(&path).is_err(), "{sql}");
    }
}

#[test]
fn exhausted_counters_rollback_creation_and_partially_written_conversion() {
    let dir = directory();
    let path = dir.path().join("store.db");
    let mut repo = Repository::create(&path, &owner()).unwrap();
    let device = SecretKey::generate();
    let event = roster(
        &Keys::generate(),
        &[&device, &SecretKey::generate()],
        &[],
        10,
    );
    repo.add_device(event.primary()).unwrap();
    let db = Connection::open(&path).unwrap();
    db.execute(
        "UPDATE counters SET contact=?1, grant=?2",
        [i64::MAX, i64::MAX - 1],
    )
    .unwrap();
    let before = repo.load().unwrap();
    assert!(repo.apply(&before, Edit::Add(peer())).is_err());
    let now = Timestamp::from_secs(10);
    let account = event.account();
    let reviewed =
        Conversion::review(before.clone(), event.confirm(account, now).unwrap(), now).unwrap();
    let changes = repo.connection.as_ref().unwrap().total_changes();
    let failure = repo.convert(reviewed, None, None, || now).unwrap_err();
    assert!(format!("{failure:#}").contains("allocate grant ID"));
    assert!(repo.connection.as_ref().unwrap().total_changes() > changes);
    assert_eq!(Repository::open(&path).unwrap().load().unwrap(), before);
}
