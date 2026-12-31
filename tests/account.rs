//! Exercise the real, isolated dev bootstrap across process boundaries.
#![cfg(unix)]

use rathole::domain::identity::AccountId;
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
    let help = launch("--help").wait_with_output().unwrap();
    assert!(help.status.success());
    assert!(!directory.exists());

    let first = launch("account");
    let second = launch("account");
    let first = first.wait_with_output().unwrap();
    let second = second.wait_with_output().unwrap();
    assert!(first.status.success() && second.status.success());
    assert_eq!(first.stdout, second.stdout);
    let pin = fs::read_to_string(directory.join("account.npub")).unwrap();
    let account = AccountId::parse_npub(&pin).unwrap();
    assert_eq!(first.stdout, format!("{}\n", account.npub()).as_bytes());
    assert!(directory.join("device.key").is_file());
    assert!(!directory.join("contacts.toml").exists());
    assert!(!directory.join("relays.toml").exists());
}
