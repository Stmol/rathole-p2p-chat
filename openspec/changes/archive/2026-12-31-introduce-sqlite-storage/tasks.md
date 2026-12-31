# Tasks

## 1. Standalone storage boundary

- [x] 1.1 Add bundled rusqlite 0.44.0, update the lockfile and document native build requirements. Verify a locked build and record available target and Rust 1.91 compatibility evidence.
- [x] 1.2 Implement explicit create and reopen operations with private files, strict versioned schema and verified connection policy. Check effective settings, duplicate creation, unsafe paths and constraint failures on real temporary databases.
- [x] 1.3 Document initialization and recovery in module docs. Exercise interrupted creation, missing files, version zero, unknown versions, altered schema, truncation and garbage. Confirm rejection without reseeding.

## 2. Public evidence and contact decisions

- [x] 2.1 Implement and document typed public role state. Reopen owner, pending and linked fixtures and verify pins, local endpoints, canonical proof bytes and rejection of inconsistent roles or pending grants.
- [x] 2.2 Persist device-only contacts, signed approvals and active subsets. Reopen a mixed store and compare exact evidence, revision, withdrawals, removed devices and effective permissions after import expiry.
- [x] 2.3 Reuse bounded proof and identity validation on reads and edits. Tamper with stored signatures, consent, canonical forms and grant references and verify all-or-error reads without document disclosure.
- [x] 2.4 Enforce active endpoint uniqueness across sources and reject self-approval. Exercise conflicting accounts, duplicate endpoints and alternate spellings and verify unchanged committed permissions.
- [x] 2.5 Implement explicit approval, successor validation and removal against current committed state. Verify partial and complete removal, replay, revision conflicts, primary changes and withdrawal retention after restart.

## 3. Transaction and runtime isolation

- [x] 3.1 Document commit and error semantics. Force failure between related writes and exercise commit failure. Verify rollback or mandatory verified reopen on uncertainty, then compare successful restart with the complete expected state.
- [x] 3.2 Exercise competing writers on the same disposable file across processes. Check visible contention and confirm stale edits cannot undo a later removal or newer accepted evidence.
- [x] 3.3 Review filesystem, SQL, diagnostics and secret boundaries. Exercise the standalone API and existing profile flows in isolation and confirm neither runtime profile starts using SQLite.
- [x] 3.4 Run cargo fmt --all -- --check, cargo clippy --locked --all-targets --all-features -- -D warnings, cargo test --locked --all-targets --all-features and openspec validate --all --strict --no-interactive. Review the final diff and record results and platform gaps.

## Workflow follow-up

- Sync the verified capability, archive the completed change and repeat strict validation.
