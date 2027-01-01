# Tasks

## 1. Verified legacy input and identity

- [x] 1.1 Confirm Change 02 has completed verification and its synced repository contract supports the planned boundaries. Compare the implementation with the migration design before extending it.
- [x] 1.2 Centralize profile path and credential checks. Exercise normal storage with isolated credential doubles and development storage with disposable homes. Verify safe handling of legacy 0755 directories, private outputs, links and permission errors.
- [x] 1.3 Reuse legacy parsers and preserve public fixtures for contacts v1 and friends v1/v2. Compare canonical endpoints, mixed active subsets, empty approvals and withdrawals. Reject competing owners, bad proofs and malformed or truncated files.
- [x] 1.4 Validate owner, pending and linked evidence against actual credentials. Test pre-account devices, interrupted first creation, lost pins, mismatches and linked operation without an owner signer. Document the role and credential boundaries in storage.

## 2. Serialized adoption and recovery

- [x] 2.1 Pass held lock guards through bootstrap and adoption. Race two account commands and race migration against account inspection with each process winning identity first. Check stable identity, bounded completion, contention diagnostics and inspection during an established session.
- [x] 2.2 Implement durable progress and restricted public backups. Verify exact source membership and contents, no credential copies, untouched settings and rejection of unsafe or changed sources.
- [x] 2.3 Import into a separate database through a creation-only path. Reopen and compare all roles, pins, proofs, decisions and effective permissions, including expired history. Force a mismatch and verify adoption stops before cutover.
- [x] 2.4 Implement verified installation, the adoption marker and repeatable retirement. Interrupt each durable phase, including initial creation and sync failures. Verify restart never adopts unknown temporary files, reimports after cutover or falls back from a lost or damaged database.
- [x] 2.5 Document the authoritative paths, backup contents, supported recovery and downgrade limits in docs/development.md. Check the instructions against isolated interrupted and completed profiles.

## 3. Application cutover

- [x] 3.1 Connect account, TUI and offline startup to the coordinator. Verify fresh and repeated startup, unchanged account output and no adoption by unrelated commands, inspection or lookup.
- [x] 3.2 Move request, link, list, approval, renewal and withdrawal to verified transactions. Test identical retries, conflicting owners, stale revisions, linked restrictions and output failures after persistence.
- [x] 3.3 Switch invitation and discovery consumers. Exercise existing offline and local relay tests, including restoration warnings, last-minute expiry checks and publication acknowledgements independent of local commits.
- [x] 3.4 Switch chat contact reads and edits. Verify permission changes after restart, failed cleanup and uncertain commits against actual committed state. Stop affected access when reconciliation cannot complete.
- [x] 3.5 Retire obsolete writers and adapt file-specific assertions without dropping legacy fixture coverage. Update architecture, user guidance and Unreleased notes. Verify no runtime path still writes legacy permissions.

## 4. Integration verification

- [x] 4.1 Exercise disposable profiles produced by the pre-cutover client and a fresh current profile. Compare every effective permission, role and credential identity across two restarts. Confirm stale documents never regain authority and a legacy launch refuses the adopted profile.
- [x] 4.2 Review the diff for trust boundaries, compatibility, lock ordering and secret disclosure. Run cargo fmt --all -- --check, cargo clippy --locked --all-targets --all-features -- -D warnings, cargo test --locked --all-targets --all-features and openspec validate --all --strict --no-interactive. Record results and platform gaps.

## Workflow follow-up

- Sync both capability deltas after Change 02, verify preserved scenarios, archive and repeat strict validation.
