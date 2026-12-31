use super::*;
use crate::domain::contact::Alias;

#[test]
fn owner_name_is_exact_local_and_preserved_by_renewal() {
    let dir = directory();
    let path = dir.path().join("store.db");
    let keys = Keys::generate();
    let device = SecretKey::generate();
    let first = roster(&keys, &[&device], &[], 100);
    let local = LocalIdentity::new(
        first.account(),
        first.primary().clone(),
        Role::Owner(Some(first.json())),
    )
    .unwrap();
    let mut repo = Repository::create(&path, &local).unwrap();
    let mut expected = repo.load().unwrap();
    assert!(expected.display_name.is_none());
    let name = Alias::new("é".repeat(64)).unwrap();
    let saved = repo.set_display_name(&expected, name.clone()).unwrap();
    assert!(
        repo.set_display_name(&expected, Alias::new("stale".into()).unwrap())
            .is_err()
    );
    expected.display_name = Some(name);
    assert_eq!(saved, expected);
    let name = Alias::new("  Je\u{301}rôme 東京 🪁  ".into()).unwrap();
    repo.set_display_name(&saved, name.clone()).unwrap();
    let next = roster(&keys, &[&device], &[], 101);
    repo.save_roster(&local, &next).unwrap();
    drop(repo);
    let restored = Repository::open(&path).unwrap().load().unwrap();
    assert_eq!(restored.display_name, Some(name));
    assert_eq!(restored.local.role(), &Role::Owner(Some(next.json())));
}

#[test]
fn pending_clears_previous_owner_name_and_linked_device_can_choose_its_own() {
    let dir = directory();
    let path = dir.path().join("store.db");
    let device = SecretKey::generate();
    let local =
        LocalIdentity::new(account(), peer_id_from_secret(&device), Role::Owner(None)).unwrap();
    let mut repo = Repository::create(&path, &local).unwrap();
    let original = repo.load().unwrap();
    let name = Alias::new("Local".into()).unwrap();
    repo.set_display_name(&original, name.clone()).unwrap();
    let owner = Keys::generate();
    let account = AccountId::from_public_key(owner.public_key()).unwrap();
    repo.request(&local, account, &Request::create(account, &device).unwrap())
        .unwrap();
    let pending = repo.load().unwrap();
    assert!(pending.display_name.is_none());
    assert!(repo.set_display_name(&pending, name.clone()).is_err());
    let db = Connection::open(&path).unwrap();
    db.execute("UPDATE local SET display_name='unexpected'", [])
        .unwrap();
    assert!(Repository::open(&path).is_err());
    db.execute("UPDATE local SET display_name=NULL", [])
        .unwrap();
    repo.link(
        &pending.local,
        test_roster(
            &owner,
            &[&SecretKey::generate(), &device],
            &[],
            Timestamp::now().as_secs(),
        ),
    )
    .unwrap();
    let linked = repo.load().unwrap();
    assert!(linked.display_name.is_none());
    let renamed = repo.set_display_name(&linked, name.clone()).unwrap();
    assert_eq!(renamed.local, linked.local);
    assert_eq!(
        Repository::open(&path)
            .unwrap()
            .load()
            .unwrap()
            .display_name,
        Some(name)
    );
}

#[test]
fn invalid_local_names_are_rejected_without_echo_or_repair() {
    let dir = directory();
    let path = dir.path().join("store.db");
    let mut repo = Repository::create(&path, &owner()).unwrap();
    let prior = repo.load().unwrap();
    let db = Connection::open(&path).unwrap();
    for invalid in [
        "  ",
        "x\u{202e}unsafe",
        "line\nfeed",
        &"é".repeat(65),
        "nSEC1invalid",
        "東京:nCRYPTsec1invalid",
    ] {
        if let Ok(name) = Alias::new(invalid.into()) {
            let error = repo.set_display_name(&prior, name).unwrap_err();
            assert!(!format!("{error:#}").contains(invalid));
            assert_eq!(repo.load().unwrap(), prior);
        }
        db.execute("UPDATE local SET display_name=?1", [invalid])
            .unwrap();
        let error = repo.load().unwrap_err();
        assert!(!format!("{error:#}").contains(invalid));
        assert!(Repository::open(&path).is_err());
        assert_eq!(
            db.query_row("SELECT display_name FROM local", [], |row| row
                .get::<_, String>(0))
                .unwrap(),
            invalid
        );
        db.execute("UPDATE local SET display_name=NULL", [])
            .unwrap();
    }
    db.execute("UPDATE local SET display_name=CAST(x'FF' AS TEXT)", [])
        .unwrap();
    assert!(repo.load().is_err());
    assert!(Repository::open(&path).is_err());
}
