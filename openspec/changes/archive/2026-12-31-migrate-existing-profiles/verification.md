# Verification

## Recovery and runtime paths (2.5 and 3.5)

- Checked the documented paths and recovery sequence against the migration coordinator. The targeted `storage::migration` suite passed 11 tests, including abrupt child-process exits at backup, import, verification, installation, marker replacement, retirement and completion. Restart checks covered both lock orders, refusal of divergent input, rejection of missing adopted state and no reimport of stale permissions.
- Inspected application and storage writes. The contacts v1 and friends v1/v2 readers supply migration only. Public document writes cover progress, the switch marker, protected backups and separate settings. Current permission changes go through SQLite.
- Targeted runs passed three legacy friends tests, one contacts v1 test and five integration tests across `account`, `command_output` and `invitations`. These checks used `cargo test --locked --offline --all-features` with the corresponding library filters or test targets.

## Disposable profile upgrades (4.1)

- The Change 01 binary created profiles in isolated development homes. Alice had contacts v1 and grants for two of Bob's endpoints. Bob had a grant for Alice. Additional profiles covered a linked secondary, a pending request and another owner.
- Across two checks after migration, the four active profiles retained their prior npubs and device listings. Retrying the pending request for the same owner returned identical bytes. Device key inode, mode, modification time and size were unchanged.
- SHA-256 digests of all 12 backed-up public documents matched the originals. Read-only SQLite inspection checked integrity, foreign keys and grants. The prior client refused all four migrated active profiles.
- Fresh creation and restart succeeded. Malformed contact input remained untouched and a missing adopted database caused a hard error. Ten concurrent account command races on legacy profiles and issuance, linking, withdrawal and replay checks on new profiles exercised additional paths.
- These runs used disposable development credentials. They did not exercise the real OS keychain, physical power loss or disk exhaustion.

## Final review and checks (4.2)

- Independent re-review confirmed fixes for directory identity checks before changing permissions, nested error reporting, digest verification after the verified phase and before retirement, and isolation of child-process tests.
- A credential fixture encountered a transient `WouldBlock` while reacquiring the profile lock. It now retains the guard. Separate process tests exercise actual lock contention and both acquisition orders.
- `cargo fmt --all -- --check` and `cargo clippy --locked --all-targets --all-features -- -D warnings` passed. The final `cargo test --locked --all-targets --all-features --quiet` run passed 344 tests, including 13 migration tests.
- `cargo check --offline --locked --all-targets --all-features` passed on Rust 1.91.0. The host checks do not establish cross-platform runtime behavior.
- `just build-client` passed. The development TUI launched and restarted in direct-only mode.
- Before sync, `openspec validate --all --strict --no-interactive` passed all 12 items and `git diff --check` passed.
