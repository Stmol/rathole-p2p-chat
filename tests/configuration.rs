//! Exercise startup validation in disposable profiles. Cases invoking the default
//! command all fail before transport binding.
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
fn rejected_settings_identify_the_document_and_field_without_input_or_directory() {
    let home = tempfile::tempdir().unwrap();
    let endpoint = iroh::SecretKey::generate().public().to_string();
    let private = home.path().join(&endpoint);
    let directory = private.join(".config/rathole");
    fs::create_dir_all(directory.join("dev")).unwrap();
    let iroh = format!(
        "built_in_version=4\nrelays=[{{url='https://invalid.test/?{endpoint}', source='user',enabled=false}}]"
    );
    let nostr = format!(
        "built_in_version=4\nrelays=[{{url='wss://invalid.test/{endpoint}',source='user',publish=false,search=false}}]"
    );
    for (path, document, expected) in [
        ("relays.toml", format!("version=2\n{iroh}"), "relays[0].url"),
        (
            "dev/config.toml",
            format!("version=1\n[network]\nmode='auto'\n[network.iroh]\n{iroh}"),
            "relays[0].url",
        ),
        (
            "dev/config.toml",
            format!(
                "version=2\n[network]\nmode='auto'\n[network.iroh]\nbuilt_in_version=4\nrelays=[]\n[network.nostr]\n{nostr}"
            ),
            "network.nostr.relays[0].url",
        ),
        (
            "config.initialized",
            endpoint.clone(),
            "invalid initialization marker",
        ),
    ] {
        let file = directory.join(path);
        fs::write(&file, &document).unwrap();
        let output = client(&home).env("HOME", &private).output().unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(output.stdout, "Opening local profile…\n".as_bytes());
        let report = String::from_utf8(output.stderr).unwrap();
        let name = file.file_name().unwrap().to_str().unwrap();
        assert_eq!(report.matches(name).count(), 1, "{report}");
        assert!(report.contains(expected), "{report}");
        assert!(!report.contains(&endpoint[..8]) && !report.contains("invalid.test"));
        assert_eq!(fs::read_to_string(&file).unwrap(), document);
        fs::remove_file(file).unwrap();
    }
}

#[test]
fn malformed_startup_data_names_the_field_or_document_without_paths() {
    use rathole::storage::{DeviceKeyStore, FileDeviceKeyStore};
    let home = tempfile::tempdir().unwrap();
    let endpoint = iroh::SecretKey::generate().public().to_string();
    let private = home.path().join(&endpoint);
    let directory = private.join(".config/rathole");
    fs::create_dir_all(directory.join("dev")).unwrap();
    let config = directory.join("dev/config.toml");
    fs::write(
        &config,
        format!(
            "version=1\n[network]\nmode='{endpoint}'\n[network.iroh]\nbuilt_in_version=4\nrelays=[]"
        ),
    )
    .unwrap();
    let mut launch = client(&home);
    launch.env("HOME", &private);
    let report = failure(&mut launch);
    assert!(
        report.contains("invalid network.mode") && !report.contains(&endpoint[..8]),
        "{report}"
    );
    fs::remove_file(config).unwrap();
    FileDeviceKeyStore::new(directory.join("device.key"))
        .save(&zeroize::Zeroizing::new(
            iroh::SecretKey::generate().to_bytes(),
        ))
        .unwrap();
    let row = format!("[[contacts]]\npeer_id = \"{endpoint}\"\n");
    fs::write(
        directory.join("contacts.toml"),
        format!("version = 1\n{row}{row}"),
    )
    .unwrap();
    let report = failure(&mut launch);
    assert!(
        report.contains("duplicate contact in contacts.toml") && !report.contains(&endpoint[..8]),
        "{report}"
    );
}

#[test]
fn interactive_paths_stay_private_even_when_diagnostic_setup_fails() {
    let home = tempfile::tempdir().unwrap();
    let endpoint = iroh::SecretKey::generate().public().to_string();
    let private = home.path().join(&endpoint);
    fs::create_dir(&private).unwrap();
    let log = private.join("session.jsonl");
    let mut launch = client(&home);
    launch
        .env("HOME", &private)
        .env("RATHOLE_LOG_FILE", &private);
    let error = failure(&mut launch);
    assert!(
        error.contains("Open diagnostic log") && error.contains("RATHOLE_LOG_FILE"),
        "{error}"
    );
    assert!(!error.contains(&endpoint[..8]));

    launch
        .env("RATHOLE_LOG_FILE", &log)
        .env("RATHOLE_TRACE_FILTER", format!("iroh={endpoint}"));
    let output = launch.output().unwrap();
    assert!(!output.status.success());
    let report = String::from_utf8([output.stdout, output.stderr].concat()).unwrap();
    assert!(
        report.contains("Start Iroh trace") && report.contains("RATHOLE_TRACE_FILTER"),
        "{report}"
    );
    assert!(!report.contains(&endpoint[..8]));
    let diagnostic = fs::read_to_string(&log).unwrap();
    assert!(diagnostic.contains(&endpoint) && diagnostic.contains("local_peer_id"));
    launch
        .env("RATHOLE_LOG_FILE", private.join("encoding.jsonl"))
        .env(
            "RATHOLE_TRACE_FILTER",
            OsStr::from_bytes(b"private-filter-\xff"),
        );
    let report = failure(&mut launch);
    assert!(report.contains("RATHOLE_TRACE_FILTER") && !report.contains("private-filter"));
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
