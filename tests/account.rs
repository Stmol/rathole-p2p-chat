//! Exercise the real, isolated dev bootstrap across process boundaries.
#![cfg(unix)]

mod common;
use common::snapshot;
use std::{
    fs,
    process::{Command, Stdio},
};

#[test]
fn concurrent_account_commands_create_one_stable_identity_offline() {
    let home = tempfile::tempdir().unwrap();
    let directory = home.path().join(".config/rathole");
    let launch = |argument| {
        Command::new(env!("CARGO_BIN_EXE_rathole"))
            .arg(argument)
            .env("HOME", home.path())
            .env("RATHOLE_STORAGE_PROFILE", "dev")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    for argument in ["--help", "--version", "contacts", "identity", "relays"] {
        let output = launch(argument).wait_with_output().unwrap();
        assert!(output.status.success(), "{argument} failed: {output:?}");
        assert!(!directory.exists());
    }

    let first = launch("account");
    let second = launch("account");
    let first = first.wait_with_output().unwrap();
    let second = second.wait_with_output().unwrap();
    assert!(first.status.success() && second.status.success());
    assert_eq!(first.stdout, second.stdout);
    let account = snapshot(&home).local.account();
    assert_eq!(first.stdout, format!("{}\n", account.npub()).as_bytes());
    assert!(directory.join("device.key").is_file());
    assert!(!directory.join("contacts.toml").exists());
    assert!(!directory.join("relays.toml").exists());
    let guard = fs::File::open(directory.join("profile.lock")).unwrap();
    guard.try_lock().unwrap();
    let inspection = launch("account").wait_with_output().unwrap();
    assert!(inspection.status.success(), "{inspection:?}");
    assert_eq!(inspection.stdout, first.stdout);
}
