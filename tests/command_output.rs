//! Close the receiving end before launch so even a one-line report fails reliably.
#![cfg(unix)]

use std::{
    fs,
    io::{Write, pipe},
    process::{Command, Stdio},
};
use tempfile::TempDir;

fn client(home: &TempDir, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rathole"));
    command
        .env("HOME", home.path())
        .env("RATHOLE_STORAGE_PROFILE", "dev")
        .args(args);
    command
}

fn closed_pipe() -> Stdio {
    let (reader, writer) = pipe().unwrap();
    drop(reader);
    writer.into()
}

fn broken_stdout(home: &TempDir, args: &[&str], input: &[u8], context: &str) {
    let mut child = client(home, args)
        .stdin(Stdio::piped())
        .stdout(closed_pipe())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    let output = child.wait_with_output().unwrap();
    let error = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(1), "{error}");
    assert!(error.contains(context), "{error}");
    assert!(error.contains("os error"), "{error}");
}

fn report(home: &TempDir, args: &[&str]) -> String {
    let output = client(home, args).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn closed_stdout_preserves_account_and_signed_invitation() {
    let home = tempfile::tempdir().unwrap();
    let directory = home.path().join(".config/rathole");
    broken_stdout(&home, &["account"], b"", "could not write account ID");
    let pin = fs::read_to_string(directory.join("account.npub")).unwrap();
    assert_eq!(report(&home, &["account"]), format!("{pin}\n"));

    broken_stdout(&home, &["invite", "create"], b"", "signed roster retained");
    let roster = directory.join("roster.json");
    let retained = fs::read(&roster).unwrap();
    broken_stdout(
        &home,
        &["devices", "list"],
        b"",
        "could not write device list",
    );
    assert!(report(&home, &["devices", "list"]).contains("Revision: "));
    assert_eq!(fs::read(roster).unwrap(), retained);
}

#[test]
fn device_changes_survive_failed_reports_and_restart() {
    let owner = tempfile::tempdir().unwrap();
    let secondary = tempfile::tempdir().unwrap();
    let account = report(&owner, &["account"]);
    let npub = account.trim_end();
    let request_args = ["devices", "request", npub];
    let marker = secondary.path().join(".config/rathole/account.npub");
    let failed = client(&secondary, &request_args)
        .stderr(closed_pipe())
        .output()
        .unwrap();
    assert_eq!(failed.status.code(), Some(1));
    assert!(failed.stdout.is_empty());
    let pending = fs::read_to_string(&marker).unwrap();
    broken_stdout(&secondary, &request_args, b"", "pending request pinned");
    let request = report(&secondary, &request_args);
    assert_eq!(pending, format!("pending-v1\n{}", request.trim_end()));
    let parsed: serde_json::Value = serde_json::from_str(&request).unwrap();
    let peer = parsed["device"]["peer_id"].as_str().unwrap();

    broken_stdout(
        &owner,
        &["devices", "approve", peer],
        request.as_bytes(),
        "device approved",
    );
    let roster = fs::read(owner.path().join(".config/rathole/roster.json")).unwrap();
    let list = ["devices", "list"];
    let approved = report(&owner, &list);
    assert!(approved.contains(&format!("Secondary: {peer}\n")));
    broken_stdout(
        &secondary,
        &["devices", "link", npub],
        &roster,
        "profile linked",
    );
    assert_eq!(report(&secondary, &list), approved);

    broken_stdout(&owner, &["devices", "revoke", peer], b"", "device revoked");
    let revoked = report(&owner, &list);
    assert!(revoked.contains(&format!("Revoked: {peer}\n")));
    assert!(!revoked.contains("Secondary: "));
}
