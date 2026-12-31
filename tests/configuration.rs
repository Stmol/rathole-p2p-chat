//! Exercise startup validation in disposable profiles. Cases invoking the default
//! command all fail before credential access, logging or transport binding.
#![cfg(unix)]

use std::{ffi::OsStr, fs, os::unix::ffi::OsStrExt, process::Command};

use rathole::{network::chat::PATH_MODE_ENV, storage::STORAGE_PROFILE_ENV};
use tempfile::TempDir;

fn client(home: &TempDir) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rathole"));
    command
        .env("HOME", home.path())
        .env(STORAGE_PROFILE_ENV, "dev")
        .env_remove(PATH_MODE_ENV);
    command
}

fn report(command: &mut Command) -> String {
    let output = command.arg("relays").output().unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn failure(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    String::from_utf8(output.stderr).unwrap()
}

#[test]
fn inspection_respects_precedence_and_never_opens_credentials() {
    let home = tempfile::tempdir().unwrap();
    let fresh = report(&mut client(&home));
    assert!(fresh.contains("shipped defaults") && fresh.contains("(auto)"));
    assert!(home.path().read_dir().unwrap().next().is_none());

    let data = home.path().join(".config/rathole");
    fs::create_dir_all(&data).unwrap();
    fs::create_dir(data.join("device.key")).unwrap();
    let legacy = data.join("relays.toml");
    fs::write(
        &legacy,
        r#"version = 2
built_in_version = 4
relays = [
  {url = "https://x.example.org", source = "built_in", enabled = false},
  {url = "https://y.example.org", source = "user", enabled = true},
]
"#,
    )
    .unwrap();
    let preview = report(client(&home).env(PATH_MODE_ENV, "direct-only"));
    for expected in [
        "legacy relays.toml",
        "Temporary override",
        "(direct-only)",
        "disabled built-in https://x.example.org",
        "enabled  user     https://y.example.org",
        "home relay candidates",
        "contact a disabled relay",
        "does not guarantee LAN isolation",
    ] {
        assert!(preview.contains(expected), "{expected} in {preview}");
    }
    assert_eq!(data.read_dir().unwrap().count(), 2);

    let config = data.join("dev/config.toml");
    fs::create_dir(config.parent().unwrap()).unwrap();
    fs::write(
        &config,
        "version=1\n[network]\nmode='direct-only'\n[network.iroh]\nbuilt_in_version=4\nrelays=[]",
    )
    .unwrap();
    let saved = report(&mut client(&home));
    assert!(saved.contains("(direct-only)") && saved.contains("No relays configured."));
    assert!(!saved.contains("Cannot start"));
    let preview = report(client(&home).env(PATH_MODE_ENV, "relay-only"));
    assert!(preview.contains("Mode without override: direct-only"));
    assert!(preview.contains("Cannot start: relay-only"));
    assert!(!data.join("config.initialized").exists());
    assert!(!data.join("profile.lock").exists());
}

#[test]
fn empty_legacy_policy_survives_rejected_launch() {
    let home = tempfile::tempdir().unwrap();
    let data = home.path().join(".config/rathole");
    fs::create_dir_all(&data).unwrap();
    let legacy = "version=2\nbuilt_in_version=5\nrelays=[]";
    fs::write(data.join("relays.toml"), legacy).unwrap();
    let error = failure(&mut client(&home));
    assert!(error.contains("auto requires an enabled relay"), "{error}");
    assert!(error.contains("RATHOLE_IROH_PATH_MODE=direct-only"));
    assert!(!data.join("device.key").exists());
    assert_eq!(
        fs::read_to_string(data.join("relays.toml")).unwrap(),
        legacy
    );
    assert_eq!(fs::read(data.join("config.initialized")).unwrap(), b"1");
    assert!(report(&mut client(&home)).contains("No relays configured."));
}

#[test]
fn invalid_mode_or_settings_block_chat_and_inspection_but_not_account() {
    let home = tempfile::tempdir().unwrap();
    let data = home.path().join(".config/rathole");
    for invalid in [OsStr::new("private\x1b"), OsStr::from_bytes(b"\xff")] {
        for args in [vec![], vec!["relays"]] {
            let error = failure(client(&home).args(args).env(PATH_MODE_ENV, invalid));
            assert!(error.contains(PATH_MODE_ENV), "{error}");
            assert!(!error.contains("private") && !error.contains('\x1b'));
        }
    }
    let config = data.join("dev/config.toml");
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    let invalid = "version=1\n[network]\nprivate=";
    fs::write(&config, invalid).unwrap();
    for args in [vec![], vec!["relays"]] {
        let error = failure(client(&home).args(args).env(PATH_MODE_ENV, "direct-only"));
        assert!(
            error.contains("config.toml") && !error.contains("private"),
            "{error}"
        );
        assert_eq!(fs::read_to_string(&config).unwrap(), invalid);
    }
    assert!(!data.join("device.key").exists());
    let account = client(&home)
        .arg("account")
        .env(PATH_MODE_ENV, "bad")
        .output()
        .unwrap();
    assert!(account.status.success(), "{account:?}");
    assert!(account.stdout.starts_with(b"npub"));
    assert!(!data.join("config.initialized").exists());
}
