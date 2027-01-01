use super::credentials::{OwnerStore, development_keys};
use super::*;
use crate::{
    domain::identity::AccountId,
    invitation::{VerifiedInvitation, request::Request, test_roster},
    network::identity::{generate_secret, peer_id_from_secret},
    storage::{DeviceKeyStore, FileDeviceKeyStore, StorageProfile::DevFile, account},
};
use nostr::{key::Keys, types::Timestamp};
use std::{
    cell::Cell,
    thread,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

thread_local! {
    static STOP:Cell<Option<&'static str>> = const {Cell::new(None)};
    static INTERRUPT:std::cell::RefCell<String> = const {std::cell::RefCell::new(String::new())};
}

use crate::storage::test_process::{payload, spawn as child};

pub(super) fn interrupt(phase: &str) -> Result<()> {
    if STOP.get() == Some(phase) {
        STOP.set(None);
        return Err(crate::storage::ParentSyncError(std::io::Error::other(
            "injected sync failure",
        ))
        .into());
    }
    if INTERRUPT.with_borrow(|target| target == phase) {
        if matches!(phase, "inspect" | "prepared" | "upgrade") {
            let path = std::env::current_dir()?;
            fs::write(path.join("ready"), "")?;
            wait_for(|| path.join("continue").exists());
        } else {
            std::process::exit(73)
        }
    }
    Ok(())
}

fn wait_for(ready: impl Fn() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(start.elapsed() < Duration::from_secs(4));
        thread::sleep(Duration::from_millis(5));
    }
}

fn launch(path: &Path) -> Result<account::Identity> {
    account::inspect(DevFile, path)
}

fn legacy(path: &Path) -> AccountId {
    let device = generate_secret();
    FileDeviceKeyStore::new(path.join("device.key"))
        .save(&Zeroizing::new(device.to_bytes()))
        .unwrap();
    let signer = development_keys(&device.to_bytes()).unwrap();
    let id = AccountId::from_public_key(signer.public_key()).unwrap();
    fs::write(path.join(MARKER), id.npub()).unwrap();
    fs::write(
        path.join(ROSTER),
        VerifiedInvitation::issue(&signer, &device, Timestamp::from_secs(100))
            .unwrap()
            .json(),
    )
    .unwrap();
    fs::write(path.join("contacts.toml"), "version = 1\ncontacts = []\n").unwrap();
    fs::write(path.join("friends.json"), r#"{"version":2,"friends":[]}"#).unwrap();
    id
}

#[test]
fn either_identity_lock_order_yields_one_profile() {
    if let Some(phase) = payload() {
        let path = &std::env::current_dir().unwrap();
        let inspect = phase == "inspect";
        INTERRUPT.set(phase);
        let id = if inspect {
            launch(path).unwrap()
        } else {
            let lock = ProfileLock::acquire(path).unwrap();
            account::bootstrap(DevFile, &lock).unwrap().0
        };
        fs::write(path.join("result"), id.account_id.npub()).unwrap();
        return;
    }
    for (phase, v1) in [
        ("inspect", false),
        ("prepared", false),
        ("inspect", true),
        ("upgrade", true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let id = legacy(path);
        if v1 {
            adopted_v1(path);
        }
        let mut process = child(path, phase);
        wait_for(|| path.join("ready").exists());
        let release = || fs::write(path.join("continue"), "").unwrap();
        if phase == "inspect" {
            let lock = ProfileLock::acquire(path).unwrap();
            release();
            assert_eq!(account::bootstrap(DevFile, &lock).unwrap().0.account_id, id);
            wait_for(|| path.join("result").exists());
        } else {
            let signal = path.join("continue");
            let unblock = thread::spawn(move || {
                thread::sleep(Duration::from_millis(60));
                fs::write(signal, "").unwrap();
            });
            assert_eq!(launch(path).unwrap().account_id, id);
            unblock.join().unwrap();
        }
        assert!(process.wait().unwrap().success());
        assert_eq!(fs::read_to_string(path.join("result")).unwrap(), id.npub());
        assert!(!upgrade::required(&path.join(DATABASE)).unwrap());
    }
}

fn adopted_v1(path: &Path) {
    private_directory(path, true).unwrap();
    let plan = Credentials::new(DevFile, path).unwrap().plan(path).unwrap();
    upgrade::tests::fixture(&path.join(DATABASE), &plan.local);
    write_public(&path.join(MARKER), ADOPTED.as_bytes()).unwrap();
    record(path, Phase::Complete).unwrap();
}

#[test]
fn older_candidates_are_retired_before_upgrade() {
    use super::upgrade::tests::{empty_v3, empty_v4, fixture};
    for (phase, create) in [
        (
            "staging",
            fixture as fn(&Path, &crate::storage::sqlite::LocalIdentity),
        ),
        ("verified", fixture),
        ("installed", fixture),
        ("marker", fixture),
        ("verified", empty_v3),
        ("marker", empty_v3),
        ("staging", empty_v4),
        ("verified", empty_v4),
        ("marker", empty_v4),
    ] {
        let home = tempfile::tempdir().unwrap();
        let path = home.path();
        let id = legacy(path);
        STOP.set(Some("backup"));
        assert!(launch(path).is_err());
        assert!(STOP.get().is_none());
        let local = Credentials::new(DevFile, path)
            .unwrap()
            .plan(path)
            .unwrap()
            .local;
        let evidence = Evidence {
            sources: sources(path).unwrap(),
            peer: local.peer().as_str().to_owned(),
            account: id.npub(),
        };
        let candidate = path.join(if matches!(phase, "staging" | "verified") {
            STAGING
        } else {
            DATABASE
        });
        create(&candidate, &local);
        let digest = files::digest(&candidate).unwrap();
        let progress = if phase == "staging" {
            Phase::Staging(evidence)
        } else {
            Phase::Verified {
                evidence,
                database: digest,
            }
        };
        record(path, progress).unwrap();
        if phase == "marker" {
            write_public(&path.join(MARKER), ADOPTED.as_bytes()).unwrap()
        }
        STOP.set(Some("upgrade"));
        assert!(launch(path).is_err());
        assert!(STOP.get().is_none());
        assert!(complete(path).unwrap());
        assert_eq!(files::digest(&path.join(DATABASE)).unwrap(), digest);
        assert!(!path.join(ROSTER).exists());
        let progress = fs::read(path.join(PROGRESS)).unwrap();
        fs::write(path.join("config.toml"), "untouched").unwrap();
        assert_eq!(launch(path).unwrap().account_id, id);
        let mut repo = repository(path).unwrap();
        let current = repo.load().unwrap();
        assert_eq!(current.local, local);
        assert!(current.display_name.is_none());
        assert_eq!(current.profiles, Default::default());
        assert_eq!(current.discovery, Default::default());
        assert_eq!(launch(path).unwrap().account_id, id);
        assert_eq!(fs::read(path.join(PROGRESS)).unwrap(), progress);
        assert_eq!(fs::read(path.join(MARKER)).unwrap(), ADOPTED.as_bytes());
        assert_eq!(fs::read(path.join("config.toml")).unwrap(), b"untouched");
        assert!(complete(path).unwrap());
    }
}

#[test]
fn inconsistent_reopen_stops_bootstrap_without_repairing_or_replacing_credentials() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path();
    let lock = ProfileLock::acquire(path).unwrap();
    let stores = Credentials {
        device: Box::<MemoryDevice>::default(),
        owner: OwnerStore::Memory(Default::default()),
    };
    let plan = stores.plan(path).unwrap();
    stores.device.save(&plan.new_device.unwrap()).unwrap();
    stores.owner.save(&plan.new_owner.unwrap()).unwrap();
    let database = path.join(DATABASE);
    upgrade::tests::empty_v4(&database, &plan.local);
    write_public(&path.join(MARKER), ADOPTED.as_bytes()).unwrap();
    record(path, Phase::Complete).unwrap();
    // MemoryDevice rejects a second save. Trap any owner write as well.
    STOP.set(Some("save-owner"));
    upgrade::tests::diverge_after_commit();
    let error = normal(&lock, &stores).err().unwrap();
    assert!(format!("{error:#}").contains("reopened SQLite upgrade differs"));
    assert_eq!(STOP.take(), Some("save-owner"));
    let stored = Repository::open(&database).unwrap().load().unwrap();
    assert_eq!(stored.local, plan.local);
    assert_eq!(
        stored.display_name.unwrap().as_str(),
        "Changed after commit"
    );
}

#[test]
fn invalid_adopted_v1_never_reimports_legacy_state() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    legacy(path);
    adopted_v1(path);
    let db = path.join(DATABASE);
    let original = fs::read(&db).unwrap();
    fs::remove_file(path.join("device.key")).unwrap();
    assert!(launch(path).is_err());
    assert_eq!(fs::read(&db).unwrap(), original);
    assert!(!path.join("device.key").exists());
    assert!(path.join(ROSTER).exists());
}

#[test]
fn abrupt_exit_restarts_from_every_public_phase() {
    if let Some(phase) = payload() {
        INTERRUPT.set(phase);
        launch(&std::env::current_dir().unwrap()).unwrap();
        panic!("child missed interruption");
    }
    for phase in [
        "backup",
        "candidate-open",
        "candidate-schema",
        "import",
        "verified",
        "installed",
        "marker",
        "retired",
        "complete",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let id = legacy(path);
        let original = sources(path).unwrap();
        fs::write(path.join("config.initialized"), "1").unwrap();
        fs::write(path.join("config.toml"), "unchanged").unwrap();
        let mut process = child(path, phase);
        assert_eq!(process.wait().unwrap().code(), Some(73));
        if matches!(phase, "candidate-open" | "candidate-schema") {
            assert!(!path.join(STAGING).exists());
            assert!(!path.join(DATABASE).exists());
            assert_eq!(sources(path).unwrap(), original);
        }
        for _ in 0..2 {
            let local = launch(path).unwrap();
            assert_eq!(local.account_id, id);
            assert_eq!(local.authority.roster().unwrap().revision(), 100);
        }
        let backup = path.join(BACKUP);
        assert_eq!(sources(&backup).unwrap(), original);
        assert_eq!(backup.read_dir().unwrap().count(), 4);
        assert_eq!(fs::read(path.join("config.initialized")).unwrap(), b"1");
        assert_eq!(fs::read(path.join("config.toml")).unwrap(), b"unchanged");
        assert!(!path.join(ROSTER).exists());
        assert!(complete(path).unwrap());
    }
}

#[test]
fn rejects_divergent_source_backup_or_candidate_and_foreign_files() {
    for name in [
        "contacts.toml",
        "legacy-backup/friends.json",
        "legacy-backup/device.key",
        STAGING,
        "rathole.db.staging-wal",
        PROGRESS,
    ] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path();
        let original = legacy(path);
        STOP.set(Some("verified"));
        assert!(launch(path).is_err());
        if name == STAGING {
            let mut repo = Repository::open(&path.join(name)).unwrap();
            let prior = repo.load().unwrap();
            repo.apply(
                &prior,
                crate::storage::sqlite::Edit::Add(peer_id_from_secret(&generate_secret())),
            )
            .unwrap();
        } else {
            fs::write(path.join(name), "changed").unwrap();
        }
        assert!(launch(path).is_err(), "{name}");
        assert_eq!(
            fs::read_to_string(path.join(MARKER)).unwrap(),
            original.npub()
        );
        assert!(!path.join(DATABASE).exists());
    }
    for name in [
        DATABASE,
        STAGING,
        "rathole.db-journal",
        "rathole.db.staging-shm",
    ] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path();
        fs::write(path.join(name), "").unwrap();
        assert!(launch(path).is_err());
        assert!(!path.join("device.key").exists());
    }
}

#[test]
fn adopted_state_never_reimports_legacy_permissions_or_recreates_missing_credentials() {
    for name in [DATABASE, MARKER, PROGRESS, "device.key"] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let local = launch(path).unwrap();
        fs::write(path.join("contacts.toml"), "corrupt").unwrap();
        assert_eq!(launch(path).unwrap().account_id, local.account_id);
        let target = path.join(name);
        fs::remove_file(&target).unwrap();
        let error = launch(path).err().expect("missing profile component");
        let issue = error.downcast_ref::<Recovery>();
        match name {
            DATABASE => assert!(matches!(issue, Some(Recovery::MissingDatabase))),
            "device.key" => assert!(matches!(issue, Some(Recovery::Credentials))),
            _ => assert!(matches!(issue, Some(Recovery::Incomplete))),
        }
        assert!(!target.exists());
        fs::write(&target, "corrupt").unwrap();
        assert!(launch(path).is_err());
        assert_eq!(fs::read(target).unwrap(), b"corrupt");
    }
}

#[derive(Default)]
struct MemoryDevice(std::cell::RefCell<Option<Zeroizing<[u8; 32]>>>);

impl DeviceKeyStore for MemoryDevice {
    fn load(&self) -> Result<Option<Zeroizing<[u8; 32]>>> {
        Ok(self.0.borrow().clone())
    }
    fn save(&self, secret: &Zeroizing<[u8; 32]>) -> Result<()> {
        assert!(self.0.replace(Some(secret.clone())).is_none());
        Ok(())
    }
}

fn normal(lock: &ProfileLock, credentials: &Credentials) -> Result<Session> {
    let guard = IdentityLock::acquire(&lock.directory)?;
    open(lock, &guard, credentials)
}

#[test]
fn first_creation_reuses_saved_credentials_and_fails_closed_after_loss() {
    for phase in [
        "prepared",
        "device",
        "save-owner",
        "owner",
        "marker",
        "complete",
    ] {
        let home = tempfile::tempdir().unwrap();
        let path = home.path();
        let stores = Credentials {
            device: Box::<MemoryDevice>::default(),
            owner: OwnerStore::Memory(Default::default()),
        };
        let lock = ProfileLock::acquire(path).unwrap();
        STOP.set(Some(phase));
        assert!(normal(&lock, &stores).is_err());
        assert!(STOP.get().is_none());
        let before = stores.device.load().unwrap();
        let OwnerStore::Memory(saved) = &stores.owner else {
            unreachable!()
        };
        let prior = saved.borrow().clone();
        if phase == "owner" {
            let persisted = saved.take().unwrap();
            assert!(normal(&lock, &stores).is_err());
            assert!(saved.borrow().is_none());
            saved.replace(Some(persisted));
        }
        let local = normal(&lock, &stores).unwrap();
        if let Some(key) = before {
            assert!(local.device == key)
        }
        if let Some(key) = prior {
            assert!(saved.borrow().as_ref() == Some(&key))
        }
        assert!(!path.join("device.key").exists());
        assert!(!path.join(BACKUP).exists());
        let secret = saved.take().unwrap();
        assert!(normal(&lock, &stores).is_err());
        assert!(saved.borrow().is_none());
        saved.replace(Some(Zeroizing::new(
            Keys::generate().secret_key().to_secret_bytes(),
        )));
        assert!(normal(&lock, &stores).is_err());
        saved.replace(Some(secret));
        assert_eq!(normal(&lock, &stores).unwrap().local, local.local);
    }
}

#[test]
fn inspection_reports_contended_unadopted_profile_without_initializing_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let _lock = ProfileLock::acquire(path).unwrap();
    let error = launch(path).err().unwrap();
    assert!(format!("{error:#}").contains("cannot exclusively lock profile"));
    assert!(!path.join("device.key").exists());
    assert!(!path.join(PROGRESS).exists());
}

#[test]
fn pending_and_linked_do_not_open_owner_keychain() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let device = generate_secret();
    let owner = Keys::generate();
    let id = AccountId::from_public_key(owner.public_key()).unwrap();
    let request = Request::create(id, &device).unwrap();
    let stores = Credentials {
        device: Box::new(MemoryDevice(std::cell::RefCell::new(Some(Zeroizing::new(
            device.to_bytes(),
        ))))),
        owner: OwnerStore::Memory(std::cell::RefCell::new(Some(Zeroizing::new([0; 32])))),
    };
    fs::write(path.join(MARKER), format!("pending-v1\n{request}")).unwrap();
    let lock = ProfileLock::acquire(path).unwrap();
    let pending = normal(&lock, &stores).unwrap();
    assert_eq!(
        pending.local.role(),
        &crate::storage::sqlite::Role::Pending(request)
    );
    assert!(pending.active().is_err());
    let mut pending = normal(&lock, &stores).unwrap();
    let event = test_roster(
        &owner,
        &[&generate_secret(), &device],
        &[],
        Timestamp::now().as_secs(),
    );
    pending.repository.link(&pending.local, event).unwrap();
    let linked = normal(&lock, &stores).unwrap().active().unwrap().0;
    assert_eq!(linked.account_id, id);
    assert!(linked.authority.signer().is_err());
}

#[test]
fn pre_account_device_is_preserved_and_pin_is_strict() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let device = Zeroizing::new([1u8; 32]);
    let store = FileDeviceKeyStore::new(path.join("device.key"));
    store.save(&device).unwrap();
    let expected = "npub1uy8jwk0rr09dmnx3p5fnx7ggkq0ks59kh83j0nl4zlgzkq7uz8fs08laer";
    assert_ne!(
        AccountId::from_public_key(
            Keys::new(nostr::key::SecretKey::from_slice(device.as_ref()).unwrap()).public_key()
        )
        .unwrap()
        .npub(),
        expected
    );
    for marker in ["", "npub1", "private material", &format!("{expected}x")] {
        fs::write(path.join(MARKER), marker).unwrap();
        let error = launch(path).err().unwrap();
        assert!(!format!("{error:#}").contains("private material"));
        assert!(!path.join(PROGRESS).exists());
    }
    fs::remove_file(path.join(MARKER)).unwrap();
    let local = launch(path).unwrap();
    assert!(!local.created);
    assert_eq!(local.account_id.npub(), expected);
    fs::remove_file(store.path()).unwrap();
    store.save(&Zeroizing::new([4; 32])).unwrap();
    assert!(launch(path).is_err());
}

#[test]
fn owner_history_must_match_both_credentials_before_backup() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    legacy(path);
    let bytes = FileDeviceKeyStore::new(path.join("device.key"))
        .load()
        .unwrap()
        .unwrap();
    let owner = development_keys(&bytes).unwrap();
    let device = iroh::SecretKey::from_bytes(&bytes);
    fs::write(path.join(ROSTER), device.public().to_string()).unwrap();
    assert!(matches!(
        launch(path)
            .err()
            .unwrap()
            .downcast_ref::<crate::storage::ProfileIssue>(),
        Some(crate::storage::ProfileIssue::LegacyRoster)
    ));
    for (keys, primary) in [(&owner, &generate_secret()), (&Keys::generate(), &device)] {
        let roster = VerifiedInvitation::issue(keys, primary, Timestamp::from_secs(100))
            .unwrap()
            .json();
        fs::write(path.join(ROSTER), &roster).unwrap();
        let error = launch(path).err().unwrap();
        assert!(matches!(
            error.downcast_ref::<crate::storage::ProfileIssue>(),
            Some(crate::storage::ProfileIssue::LegacyRoster)
        ));
        assert!(format!("{error:#}").contains("does not match local account and device"));
        assert_eq!(fs::read_to_string(path.join(ROSTER)).unwrap(), roster);
        assert!(!path.join(BACKUP).exists());
    }
    fs::remove_file(path.join(MARKER)).unwrap();
    assert!(launch(path).is_err());
    assert!(!path.join(PROGRESS).exists());
}

#[cfg(unix)]
#[test]
fn only_private_unshared_profile_files_are_accepted() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    legacy(path);
    let mode = |mode| fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    mode(0o777);
    assert!(launch(path).is_err());
    mode(0o755);
    let link = path.join("identity.lock");
    symlink(path.join("absent"), &link).unwrap();
    assert!(launch(path).is_err());
    assert!(!path.join("absent").exists());
    fs::remove_file(link).unwrap();
    let alias = path.join("alias");
    for name in [
        MARKER,
        ROSTER,
        "friends.json",
        "contacts.toml",
        "device.key",
    ] {
        fs::hard_link(path.join(name), &alias).unwrap();
        assert!(launch(path).is_err());
        fs::remove_file(&alias).unwrap();
    }
    assert!(!path.join(PROGRESS).exists());
    launch(path).unwrap();
    let permissions = |path: &Path| path.metadata().unwrap().permissions().mode() & 0o777;
    assert_eq!(permissions(path), 0o700);
    assert_eq!(permissions(&path.join(BACKUP)), 0o700);
    for file in path.join(BACKUP).read_dir().unwrap() {
        assert_eq!(permissions(&file.unwrap().path()), 0o600);
    }
    for name in [MARKER, PROGRESS, DATABASE, "profile.lock", "identity.lock"] {
        assert_eq!(permissions(&path.join(name)), 0o600);
    }
}

#[test]
fn verified_database_header_cannot_change_before_cutover() {
    for (phase, name) in [("verified", STAGING), ("installed", DATABASE)] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let owner = legacy(path);
        STOP.set(Some(phase));
        assert!(launch(path).is_err());
        assert!(STOP.get().is_none());
        let progress = fs::read(path.join(PROGRESS)).unwrap();
        let store = path.join(name);
        let snapshot = Repository::open(&store).unwrap().load().unwrap();
        rusqlite::Connection::open(&store)
            .unwrap()
            .pragma_update(None, "application_id", 42)
            .unwrap();
        assert_eq!(Repository::open(&store).unwrap().load().unwrap(), snapshot);
        let error = launch(path).err().unwrap();
        assert!(format!("{error:#}").contains("differs from verified candidate"));
        assert_eq!(fs::read(path.join(PROGRESS)).unwrap(), progress);
        assert_eq!(fs::read_to_string(path.join(MARKER)).unwrap(), owner.npub());
        assert!(store.exists());
        assert!(path.join(ROSTER).exists());
    }
}

#[test]
fn unverified_candidate_must_have_no_extra_identity_history() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let owner = legacy(path);
    let peer = peer_id_from_secret(&generate_secret());
    fs::write(
        path.join("contacts.toml"),
        format!(
            "version = 1\n[[contacts]]\npeer_id = \"{}\"\n",
            peer.as_str()
        ),
    )
    .unwrap();
    STOP.set(Some("import"));
    assert!(launch(path).is_err());
    assert!(STOP.get().is_none());
    let store = path.join(STAGING);
    let edit = |sql| {
        rusqlite::Connection::open(&store)
            .unwrap()
            .execute_batch(sql)
            .unwrap()
    };
    edit("INSERT INTO refresh_relays(relay) VALUES('wss://unexpected.example/')");
    assert!(
        format!("{:#}", launch(path).err().unwrap()).contains("unexpected public profile data")
    );
    edit("DELETE FROM refresh_relays; UPDATE local SET display_name='unexpected'");
    assert!(launch(path).is_err());
    edit("UPDATE local SET display_name=NULL; UPDATE contacts SET alias='unexpected'");
    assert!(launch(path).is_err());
    edit("UPDATE contacts SET alias=NULL; UPDATE counters SET grant=42");
    assert!(launch(path).is_err());
    assert_eq!(fs::read_to_string(path.join(MARKER)).unwrap(), owner.npub());
    assert!(!path.join(DATABASE).exists());
}

#[test]
fn switched_but_unretired_store_must_still_match_verified_candidate() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    legacy(path);
    STOP.set(Some("marker"));
    assert!(launch(path).is_err());
    let mut changed = Repository::open(&path.join(DATABASE)).unwrap();
    let original = changed.load().unwrap();
    changed
        .apply(
            &original,
            crate::storage::sqlite::Edit::Add(peer_id_from_secret(&generate_secret())),
        )
        .unwrap();
    drop(changed);
    let error = launch(path).err().unwrap();
    assert!(format!("{error:#}").contains("changed before retirement"));
    assert!(path.join(ROSTER).exists());
}

#[cfg(unix)]
#[test]
fn replacing_a_checked_directory_cannot_redirect_permission_changes() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("profile");
    let other = dir.path().join("other");
    fs::create_dir(&path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    let checked = path.symlink_metadata().unwrap();
    fs::rename(&path, &other).unwrap();
    symlink(&other, &path).unwrap();
    assert!(files::restrict_directory(&path, &checked).is_err());
    assert_eq!(
        other.metadata().unwrap().permissions().mode() & 0o777,
        0o755
    );
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(files::restrict_directory(&path, &checked).is_err());
    assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o755);
}
