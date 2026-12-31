# Tasks

## 1. Verified storage model

- [x] 1.1 Preserve v3/v4 input manifests, readers and receipt validation. Exercise real v4 files for each role, including owner with and without consent, and reject tampered scope, acknowledgements and schema before migration.
- [x] 1.2 Implement typed publication kinds, approved event bytes, scoped reservations and bounded metadata parsing. Test author, event ID, signature, kind, timestamp, duplicate fields, unsafe labels and unknown metadata preservation. Document the distinction between evidence, cache and approval in module contracts.
- [x] 1.3 Define the exact v5 schema and verified snapshot reader for profiles, publication, targets and refresh decisions. Test fresh creation and reopening, missing mandatory rows, invalid combinations, mismatched derived columns and orphan references.

## 2. Durable operations

- [x] 2.1 Implement per-kind production writes, reservation, completion and withdrawal through the repository transaction boundary. Reopen after partial success on a shared relay and verify isolation across kinds, generations, event IDs, attempts and destination changes.
- [x] 2.2 Route existing roster operations explicitly through kind 32187. Exercise real startup eligibility and reservation checks after restart, including expired and interrupted work. Verify no metadata dispatch, stale acknowledgement or retry budget reset.
- [x] 2.3 Persist self and approved friend profiles and remove friend cache on final grant loss. Round-trip a signed event without nip05 and prove unapproved candidates cannot populate cache, stale edits fail and private labels, evidence and approved bytes remain intact.
- [x] 2.4 Persist independent refresh relay consent and per-contact results and times. Reopen after success, empty and failed results. Verify settings cannot expand consent, invalid schedules fail and removal or withdrawal clears affected schedules. Document these repository invariants.

## 3. Offline conversion and recovery

- [x] 3.1 Integrate v5 creation, adoption projection and locked immediate upgrade with source recheck, precommit comparison and reopen reconciliation. Verify fresh, adopted and v1–v4 paths on disk, including repeated startup and unchanged adoption markers.
- [x] 3.2 Compare complete before/after decisions and effective endpoint ownership for owner, linked and pending v4 stores. Cover removals, withdrawals, aliases, bindings, conflicts, disabled targets, opt-out generation and mixed outcomes. Check exact roster bytes, retry timing and receipts, empty new decisions, unchanged relay settings and offline operation.
- [x] 3.3 Extend upgrade interruption tests through rollback, process exit and uncertain commit. Verify only intact source or equivalent v5 survives and inconsistent results stop bootstrap without repair, permission release or credential writes.
- [x] 3.4 Update docs/development.md, affected architecture and module contracts and CHANGELOG.md under Unreleased. Compare documented version, restart, older-client limitation and privacy defaults with the verified conversion.

## 4. Integration review

- [x] 4.1 Review the diff for trust boundaries, secret exposure, stale updates and accidental expansion of consent. Confirm test fixtures exercise production repository paths and no network feature, provider or promised interface changed.
- [x] 4.2 Run cargo fmt --all -- --check, cargo clippy --locked --all-targets --all-features -- -D warnings and cargo test --locked --all-targets --all-features. Verify task counts and run openspec validate --all --strict --no-interactive.

## Workflow follow-up

- After implementation and review, sync the sqlite-storage delta, archive and validate the resulting specs.
