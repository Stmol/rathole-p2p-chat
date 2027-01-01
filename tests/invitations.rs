//! Keep inspection side-effect free and require independent confirmation
//! before bootstrap, through the actual CLI and dev profile paths.
#![cfg(unix)]

mod common;
use assert_cmd::cargo::cargo_bin_cmd;
use common::snapshot;
use tempfile::TempDir;

fn client(home: &TempDir) -> assert_cmd::Command {
    let mut command = cargo_bin_cmd!("rathole");
    command
        .env("HOME", home.path())
        .env("RATHOLE_STORAGE_PROFILE", "dev");
    command
}

#[test]
fn offline_invitation_exchange_requires_explicit_mutual_approval() {
    let alice = tempfile::tempdir().unwrap();
    let bob = tempfile::tempdir().unwrap();
    let create = |home| {
        client(home)
            .args(["invite", "create"])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone()
    };
    let account = |home| {
        String::from_utf8(
            client(home)
                .arg("account")
                .assert()
                .success()
                .get_output()
                .stdout
                .clone(),
        )
        .unwrap()
        .trim_end()
        .to_owned()
    };
    let approve = |home, npub: &str, event: &[u8]| {
        client(home)
            .args(["invite", "accept", npub])
            .write_stdin(event)
            .assert()
    };

    let invitation = create(&alice);
    let alice_id = account(&alice);
    let bob_dir = bob.path().join(".config/rathole");
    client(&bob)
        .args(["invite", "inspect"])
        .write_stdin(invitation.clone())
        .assert()
        .success()
        .stdout(predicates::str::contains(&alice_id));
    let unrelated = rathole::domain::identity::AccountId::from_public_key(
        nostr::key::Keys::generate().public_key(),
    )
    .unwrap();
    approve(&bob, &unrelated.npub(), &invitation).failure();
    assert!(!bob_dir.exists());

    let inconsistent = tempfile::tempdir().unwrap();
    account(&inconsistent);
    let directory = inconsistent.path().join(".config/rathole");
    let database = rusqlite::Connection::open(directory.join("rathole.db")).unwrap();
    database
        .execute("UPDATE local SET proof = '{'", [])
        .unwrap();
    client(&inconsistent)
        .arg("account")
        .assert()
        .failure()
        .stdout("")
        .stderr(predicates::str::contains("SQLite"));
    approve(&inconsistent, &alice_id, &invitation)
        .failure()
        .stderr(predicates::str::contains("SQLite"));
    assert!(!directory.join("friends.json").exists());
    let proof: String = database
        .query_row("SELECT proof FROM local", [], |row| row.get(0))
        .unwrap();
    assert_eq!(proof, "{");

    approve(&bob, &alice_id, &invitation).success();
    assert_eq!(snapshot(&bob).approvals[0].account().npub(), alice_id);
    assert!(snapshot(&alice).approvals.is_empty());
    approve(&alice, &account(&bob), &create(&bob)).success();
    for (home, other) in [(&alice, &bob), (&bob, &alice)] {
        let directory = home.path().join(".config/rathole");
        let state = snapshot(home);
        assert_eq!(state.approvals.len(), 1);
        assert_eq!(
            state.approvals[0].active(),
            std::slice::from_ref(snapshot(other).local.peer())
        );
        assert!(!directory.join("friends.json").exists());
        assert!(!directory.join("roster.json").exists());
        assert!(!directory.join("contacts.toml").exists());
    }
    std::fs::remove_file(bob_dir.join("account.npub")).unwrap();
    client(&bob)
        .arg("account")
        .assert()
        .failure()
        .stderr(predicates::str::contains("missing account.npub"));
    assert!(!bob_dir.join("account.npub").exists());
}

#[test]
fn secondary_link_is_explicit_persistent_and_never_grants_account_authority() {
    use predicates::str::contains;
    use std::fs;
    let owner = tempfile::tempdir().unwrap();
    let secondary = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let base = |home: &TempDir| home.path().join(".config/rathole");
    let run = |home, args: &[&str]| {
        client(home)
            .args(args)
            .assert()
            .success()
            .get_output()
            .stdout
            .clone()
    };
    let owner_key = String::from_utf8(run(&owner, &["account"])).unwrap();
    let npub = owner_key.trim_end();
    let request = run(&secondary, &["devices", "request", npub]);
    let parsed: serde_json::Value = serde_json::from_slice(&request).unwrap();
    let peer = parsed["device"]["peer_id"].as_str().unwrap();
    let approved = client(&owner)
        .args(["devices", "approve", peer])
        .write_stdin(request.clone())
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let link = |home| {
        client(home)
            .args(["devices", "link", npub])
            .write_stdin(approved.clone())
            .assert()
    };

    link(&other).failure();
    assert!(!base(&other).join("account.npub").exists());
    let other_account = run(&other, &["account"]);
    link(&other).failure();
    assert_eq!(run(&other, &["account"]), other_account);

    let original = snapshot(&secondary);
    assert_eq!(run(&secondary, &["devices", "request", npub]), request);
    client(&secondary)
        .args([
            "devices",
            "request",
            std::str::from_utf8(&other_account).unwrap().trim_end(),
        ])
        .assert()
        .failure()
        .stderr(contains("pending request"));
    for args in [
        vec![],
        vec!["account"],
        vec!["invite", "create"],
        vec!["invite", "accept", npub],
    ] {
        client(&secondary)
            .args(args)
            .write_stdin(approved.clone())
            .assert()
            .failure()
            .stderr(contains("device link pending"));
    }
    assert!(!base(&secondary).join("friends.json").exists());
    assert_eq!(snapshot(&secondary), original);
    let event: serde_json::Value = serde_json::from_slice(&approved).unwrap();
    let roster: serde_json::Value =
        serde_json::from_str(event["content"].as_str().unwrap()).unwrap();
    let primary = roster["devices"][0]["peer_id"].as_str().unwrap();
    let database = rusqlite::Connection::open(base(&secondary).join("rathole.db")).unwrap();
    database.execute_batch("UPDATE counters SET contact=1, grant=1 WHERE id=1; INSERT INTO contacts(id) VALUES(1);").unwrap();
    database
        .execute(
            "INSERT INTO grants(peer,id,contact) VALUES (?1,1,1)",
            [primary],
        )
        .unwrap();
    link(&secondary)
        .failure()
        .stderr(contains("pending SQLite identity cannot have contacts"));
    database
        .execute("DELETE FROM grants WHERE peer = ?1", [primary])
        .unwrap();
    database
        .execute_batch(
            "DELETE FROM contacts WHERE id=1; UPDATE counters SET contact=0, grant=0 WHERE id=1;",
        )
        .unwrap();
    drop(database);
    assert_eq!(snapshot(&secondary), original);
    link(&secondary).success();
    let linked = snapshot(&secondary);
    link(&secondary).success();
    assert_eq!(snapshot(&secondary), linked);
    assert_eq!(run(&secondary, &["account"]), owner_key.as_bytes());
    client(&secondary)
        .args(["devices", "list"])
        .assert()
        .success()
        .stdout(contains(peer));
    client(&secondary)
        .args(["invite", "create"])
        .assert()
        .failure()
        .stderr(contains("cannot sign"));
    client(&secondary)
        .args(["discover", "publish", "--relay", "ws://127.0.0.1:1"])
        .assert()
        .failure()
        .stderr(contains("cannot sign"));
    client(&secondary)
        .args(["devices", "revoke", peer])
        .assert()
        .failure()
        .stderr(contains("cannot sign"));
    client(&secondary)
        .args(["devices", "approve", peer])
        .write_stdin(request.clone())
        .assert()
        .failure()
        .stderr(contains("cannot sign"));
    assert!(!base(&secondary).join("roster.json").exists());

    let another = tempfile::tempdir().unwrap();
    let next_request = run(&another, &["devices", "request", npub]);
    let next_device = snapshot(&another).local.peer().clone();
    let newer = client(&owner)
        .args(["devices", "approve", next_device.as_str()])
        .write_stdin(next_request)
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    client(&secondary)
        .args(["devices", "link", npub])
        .write_stdin(newer)
        .assert()
        .success();
    let updated = snapshot(&secondary);
    assert_ne!(updated, linked);
    link(&secondary).failure();
    assert_eq!(snapshot(&secondary), updated);

    let revoked = run(&owner, &["devices", "revoke", peer]);
    client(&other)
        .args(["invite", "accept", npub])
        .write_stdin(revoked.clone())
        .assert()
        .success()
        .stderr(contains(format!(
            "Primary: {primary}\nSecondary: {}\nRevoked: {peer}",
            next_device.as_str()
        )));
    client(&owner)
        .args(["devices", "approve", peer])
        .write_stdin(request)
        .assert()
        .failure()
        .stderr(contains("permanently revoked"));
    client(&other)
        .args(["invite", "inspect"])
        .write_stdin(revoked)
        .assert()
        .success()
        .stdout(contains(format!("Revoked: {peer}")));
    fs::remove_file(base(&owner).join("account.npub")).unwrap();
    client(&owner)
        .arg("account")
        .assert()
        .failure()
        .stderr(contains("missing account.npub"));
    fs::remove_file(base(&secondary).join("device.key")).unwrap();
    client(&secondary)
        .arg("account")
        .assert()
        .failure()
        .stderr(contains("missing device key"));
}

#[tokio::test]
async fn ordinary_approval_never_converts_an_independent_contact() {
    use futures_util::{SinkExt, StreamExt};
    use rathole::storage::{DeviceKeyStore, FileDeviceKeyStore};
    use serde_json::{Value, json};
    use tokio_tungstenite::{accept_async, tungstenite::Message};

    let owner = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let event = client(&owner)
        .args(["invite", "create"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let author = snapshot(&owner).local;
    let npub = author.account().npub();
    let directory = local.path().join(".config/rathole");
    std::fs::create_dir_all(&directory).unwrap();
    FileDeviceKeyStore::new(directory.join("device.key"))
        .save(&zeroize::Zeroizing::new(
            iroh::SecretKey::generate().to_bytes(),
        ))
        .unwrap();
    std::fs::write(
        directory.join("contacts.toml"),
        format!(
            "version = 1\n[[contacts]]\npeer_id = \"{}\"\n",
            author.peer().as_str()
        ),
    )
    .unwrap();
    client(&local).arg("account").assert().success();
    let independent = snapshot(&local);
    assert!(independent.owner(author.peer()).is_some());
    client(&local)
        .args(["invite", "accept", &npub])
        .write_stdin(event.clone())
        .assert()
        .failure()
        .stderr(predicates::str::contains(
            "separate conversion approval is required",
        ));
    assert_eq!(snapshot(&local), independent);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let mut command = client(&local);
    command.args(["discover", "add", &npub, &npub, "--relay", &url]);
    let remote = async {
        let (socket, _) = listener.accept().await.unwrap();
        let mut ws = accept_async(socket).await.unwrap();
        let req: Value =
            serde_json::from_slice(&ws.next().await.unwrap().unwrap().into_data()).unwrap();
        assert_eq!(req[0], "REQ");
        let proof: Value = serde_json::from_slice(&event).unwrap();
        for response in [json!(["EVENT", req[1], proof]), json!(["EOSE", req[1]])] {
            ws.send(Message::text(response.to_string())).await.unwrap();
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(12), async {
        let (_, result) = tokio::join!(
            remote,
            tokio::task::spawn_blocking(move || command.output().unwrap())
        );
        let result = result.unwrap();
        assert!(!result.status.success());
        assert!(
            String::from_utf8_lossy(&result.stderr)
                .contains("separate conversion approval is required"),
            "{result:?}"
        );
    })
    .await
    .unwrap();
    assert_eq!(snapshot(&local), independent);
}
