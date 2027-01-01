# Tasks

## 1. Settings boundary

- [x] 1.1 Resolve settings, legacy and marker paths from the existing storage profile. Document paths in `docs/development.md` and test normal and development isolation with shared home, XDG overrides and invalid profiles.
- [x] 1.2 Implement strict v1 decoding and deterministic serialization with shared mode and relay validation. Document the schema and formatting policy beside the storage code. Round-trip the design example and test unknown fields at each level, duplicates, disabled rows, truncation, invalid UTF-8, sensitive URLs and safe error output.
- [x] 1.3 Introduce a strict read-only legacy decoder and explicit absent, legacy and current source states. Verify v2 fixtures preserve custom rows, order, revision, disabled and empty lists. Reject incompatible versions, inaccessible files, links and invalid legacy rows.

## 2. Establish one authority

- [x] 2.1 Implement the locked adoption sequence with the durable public writer. Document recovery and downgrade limits in `docs/development.md`. Test competing writers, owner-only Unix writes, interruptions around each replacement, malformed markers with and without settings, stale legacy coexistence and missing settings after adoption.
- [x] 2.2 Share validated resolution between chat startup and read-only relay inspection. Document precedence in `README.md`. Verify fresh defaults, saved and overridden modes, invalid overrides, read-only inspection without credentials, failure before incompatible binds and unaffected account commands using isolated profiles.

## 3. Apply edits through the existing session

- [x] 3.1 Replace the old relay writer and separate mode mutation with one validated session operation. Test both saved and active last-relay constraints, recovery from an empty legacy list, temporary mode edits, stale external changes and restarted settings. Confirm no write path to legacy settings remains.
- [x] 3.2 Implement visible failure handling and rollback around transport replacement. Inject failures before replacement, during parent sync, at bind, during restoration and during previous endpoint shutdown. Verify live policy, saved bytes, UI status, edit blocking and restart behavior for each outcome. Update the session contract in `docs/architecture.md`.
- [x] 3.3 Explain persistence, temporary overrides and recurring multicast disclosure in the existing Relays tab. Verify messages before selection at narrow and regular sizes with component tests, including a failed edit. Update `README.md` and `CHANGELOG.md` under Unreleased to match observed behavior.

## 4. Integration verification

- [x] 4.1 Exercise two disposable clients through inspection, adoption, mode and relay edits, reconnect and restart. In auto mode, disable X for Alice with Y enabled while Bob uses X as his home relay. Verify Alice's Relays tab and read-only `rathole relays` explain home relay selection and direct-only limits. Confirm X stays disabled for Alice without requiring or ruling out traffic through X. Verify stable peer identity, unchanged grants, no uncertain-message replay, no implicit multicast and no silent relay restoration. Record evidence with the task.
  - Two signed macOS clients ran in separate PTYs with disposable development homes and two loopback Iroh 1.7.0 relays. Read-only inspection worked with an override before credential creation. Adoption preserved v2 revision 73, legacy bytes, contacts and peer IDs. The new settings had mode `0600` and the marker contained only `1`.
  - Both views explained relay scope and direct-only limits. The TUI warned before selection. After restart in auto, Alice kept X disabled and Y enabled. Traces showed home Y for Alice and X for Bob, with no mDNS events observed in auto. No packets were captured.
  - Both saved direct-only in the TUI and reconnected after Bob restarted. Alice disabled her last relay and both rows stayed disabled after restart. Each of four messages arrived once. Three were confirmed and one remained unconfirmed when Bob was paused before acknowledgment. No replay was observed.
  - At 24×8, `2 x j j Enter` left the mode unchanged through resize. An external edit blocked further changes and produced a warning and exit status 1. Restart preserved the external file and peer ID.
- [x] 4.2 Review the diff for trust boundaries, leakage, compatibility and failure recovery. Record results for `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets --all-features -- -D warnings`, `cargo test --locked --all-targets --all-features` and `openspec validate --all --strict --no-interactive`.
  - Two independent reviews found five issues. Fixes kept stale or failed rollback states visible and blocked in the TUI, retained rollback errors on exit, gated input at small sizes, bounded marker reads and synced the parent directory on adoption retry. Follow-up review found no remaining issues.
  - Separate checks confirmed empty v2 lists survived adoption, diagnostics withheld a rejected token and missing settings after adoption blocked re-import.
  - All four checks and `git diff --check` passed. With local sockets available, 328 tests passed (318 library and 10 others, up from 310 total). Strict validation passed 9/9 before sync.
