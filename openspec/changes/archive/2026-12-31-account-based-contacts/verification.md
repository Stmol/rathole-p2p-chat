# Verification

## Profile continuity and recovery (1.1, 2.1–2.3)

Change 03 was archived and synced in `34fe9a6`. The upgrade fixtures in `src/storage/sqlite/upgrade/tests.rs` use the exact v1 schema for owner, linked and pending roles. The targeted migration and upgrade checks passed 21 tests, and the account integration check passed.

The tests cover a rollback during schema replacement, a child process exiting with an outstanding rollback journal and an injected failure after commit. Reopening under lock distinguishes intact v1 from complete v2. Invalid schema, credentials, proofs or grants block conversion. A decision changed during credential verification cannot be overwritten.

## Disposable development profiles

- The Change 03 database had two contacts and three active grants. After upgrading and withdrawing one grant, CLI restart preserved both contact IDs and both surviving grant IDs. Replay of the older roster failed. The v1 client rejected schema v2.
- A fresh profile retained one of its two grants after withdrawal. The CLI refused an approval overlapping an independent device without converting that contact.
- Read-only SQLite integrity and foreign key checks passed. These checks used local development profiles. They do not establish physical power-loss behavior or keychain recovery.

## Revocation (3.4)

`whole_contact_cleanup_failure_retires_connected_and_dialing_grants` passed. A cleanup error left both the connected and dialing sessions retired while preserving another contact's access. Reopening confirmed the removal and subsequent approval reported the grants being restored.

## Integration and review (4.1, 4.2)

- Independent review and re-review covered two fixes. Failed reconciliation invalidates the contact book. A read failure cannot establish a committed edit. Only an uncertain commit with a matching complete proposed snapshot can do so.
- The changes preserve CLI flags, environment, peer text, contacts.toml v1 and CBOR v1. The incompatibility affects older readers of the local SQLite schema.
- `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets --all-features -- -D warnings` and `cargo test --locked --all-targets --all-features --quiet` passed with 353 unit and 11 integration tests. Rust 1.91.0 passed `cargo check --locked --offline --all-targets --all-features`.
- `just build-client` produced the signed client. Two local PTYs exercised direct-only mode with relays disabled and a restart of Bob's client. Each of four unique messages appeared at the recipient and returned an acceptance receipt.
- `git diff --check` and `openspec validate --all --strict --no-interactive` passed before sync. The OpenSpec check covered 13 items.
