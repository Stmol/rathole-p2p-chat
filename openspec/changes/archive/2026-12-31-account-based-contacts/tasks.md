# Tasks

## 1. Contact and grant identities

- [x] 1.1 Confirm Change 03 is complete against the adopted profile spec. Record Change 04 in PLAN.md and verify the v1 fixture inventory covers owner, pending and linked profiles.
- [x] 1.2 Define and document typed local contacts, aliases and grant instances. Test invalid IDs, alias boundaries, terminal controls, duplicate display names and stable generic labels. Verify unchanged TOML v1 fixture round trips.
- [x] 1.3 Add the v2 schema and verified snapshot with durable ID allocation. Exercise duplicate ownership, bad references, invalid proofs, exhausted counters, orphan decisions and pending profiles in disposable stores.

## 2. Upgrade and recovery

- [x] 2.1 Preserve the exact v1 reader and implement transactional conversion. Compare before and after reopening for mixed independent and signed decisions, expired events, partial and total removal, withdrawals, historical overlap and each role.
- [x] 2.2 Integrate fresh v2 creation and upgrade after verified adoption. Exercise interrupted Change 03 staging and installation, repeated startup, both account inspection lock orders and inspection without identity.
- [x] 2.3 Inject rollback, process interruption and ambiguous commit. Verify complete v1 or equivalent v2 under lock, rejection of malformed and unsupported stores and no legacy fallback. Document one-way recovery in docs/development.md and the upgrade under Unreleased.

## 3. Application decisions

- [x] 3.1 Route ordinary edits and acceptance through verified ownership. Test local rename and clear, stale edits, retained IDs on renewal, warning failures, identical replay and fresh grants for A → B → A. Keep endpoint selection tests passing.
- [x] 3.2 Implement separate application review and confirmed conversion under the held lock. Exercise matching primary and secondary cases, preserving ID and alias through restart. Verify both existing CLI approval paths still reject collisions.
- [x] 3.3 Test cancellation, changed proof or grant, expiry, self-approval, account history, multiple matches, contested ownership and write faults. Verify no partial decision or automatic retry and prove a later signed withdrawal leaves no legacy permission after replay.
- [x] 3.4 Implement whole-contact removal alongside single-grant removal. Test admission blocking during reconnect, cleanup failure, retained history, restoration warnings and verified restart. Document ownership and the Change 05 queue boundary in docs/architecture.md.

## 4. Integration review

- [x] 4.1 Exercise a disposable migrated development profile and a fresh one through approval, removal and restart. Compare permissions and verify unchanged CLI, environment, peer text and wire fixtures. Review the diff for stale authority, secret exposure, terminal injection and storage failures.
- [x] 4.2 Run `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets --all-features -- -D warnings`, `cargo test --locked --all-targets --all-features` and `openspec validate --all --strict --no-interactive`. Verify task counts and record results in PLAN.md.

## Workflow follow-up

- After implementation and review, sync all three deltas preserving unrelated scenarios, archive the completed change and repeat strict validation.
