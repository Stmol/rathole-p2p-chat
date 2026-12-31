//! Keep inspection side-effect free and require independent confirmation
//! before bootstrap, through the actual CLI and dev profile paths.
#![cfg(unix)]

use assert_cmd::cargo::cargo_bin_cmd;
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
    let roster = directory.join("roster.json");
    std::fs::write(&roster, "{").unwrap();
    client(&inconsistent)
        .arg("account")
        .assert()
        .failure()
        .stdout("")
        .stderr(predicates::str::contains("invalid roster.json"));
    approve(&inconsistent, &alice_id, &invitation)
        .failure()
        .stderr(predicates::str::contains("invalid roster.json"));
    assert!(!directory.join("friends.json").exists());
    assert_eq!(std::fs::read_to_string(roster).unwrap(), "{");

    approve(&bob, &alice_id, &invitation).success();
    assert!(bob_dir.join("friends.json").is_file());
    assert!(!alice.path().join(".config/rathole/friends.json").exists());
    approve(&alice, &account(&bob), &create(&bob)).success();
    for home in [&alice, &bob] {
        let directory = home.path().join(".config/rathole");
        assert!(directory.join("friends.json").is_file());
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

    let marker = base(&secondary).join("account.npub");
    let original = fs::read(&marker).unwrap();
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
    assert_eq!(fs::read(&marker).unwrap(), original);
    let contacts = base(&secondary).join("contacts.toml");
    let event: serde_json::Value = serde_json::from_slice(&approved).unwrap();
    let roster: serde_json::Value =
        serde_json::from_str(event["content"].as_str().unwrap()).unwrap();
    let primary = roster["devices"][0]["peer_id"].as_str().unwrap();
    fs::write(
        &contacts,
        format!("version = 1\n[[contacts]]\npeer_id = \"{primary}\"\n"),
    )
    .unwrap();
    link(&secondary)
        .failure()
        .stderr(contains("existing contacts"));
    assert_eq!(fs::read(&marker).unwrap(), original);
    fs::remove_file(contacts).unwrap();
    link(&secondary).success();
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

    let revoked = run(&owner, &["devices", "revoke", peer]);
    client(&other)
        .args(["invite", "accept", npub])
        .write_stdin(revoked.clone())
        .assert()
        .success()
        .stderr(contains(format!("Primary: {primary}\nRevoked: {peer}")));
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
