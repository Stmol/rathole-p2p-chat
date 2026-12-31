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

    approve(&bob, &alice_id, &invitation).success();
    assert!(bob_dir.join("friends.json").is_file());
    assert!(!alice.path().join(".config/rathole/friends.json").exists());
    approve(&alice, &account(&bob), &create(&bob)).success();
    for home in [&alice, &bob] {
        let directory = home.path().join(".config/rathole");
        assert!(directory.join("friends.json").is_file());
        assert!(!directory.join("contacts.toml").exists());
    }
}
