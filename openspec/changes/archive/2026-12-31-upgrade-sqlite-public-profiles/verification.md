# Stage 11 verification

## Scope and review

The independent medium-effort caveman-review identified loss of relay hint provenance at the persistence boundary and a secret-prefix check that missed escaped content in nested JSON keys and strings. Both cases were reproduced, fixed and covered by regression tests. Follow-up static review found no blockers.

Publication and refresh persistence reject request-local relay hints. The metadata reader checks decoded keys and strings before duplicate fields can collapse. The application still reserves and dispatches roster events only. One clarification to the design is that removing publication permission in settings restricts applicable destinations across both stored kinds. This can only narrow existing consent. Explicit roster opt-out affects only the roster.

## Automated checks

The implementation run passed these checks on the final code.

- `cargo fmt --all -- --check`
- `cargo clippy --locked --all-targets --all-features -- -D warnings`
- `cargo test --locked --all-targets --all-features` with loopback access. The seven suites passed 468, 2, 1, 2, 6, 3 and 1 tests respectively, totalling 483 passed, zero failed and zero ignored.
- `git diff --check`
- `openspec validate --all --strict --no-interactive` passed all 13 items before archive.

On-disk tests cover verified v4 role and decision preservation, interrupted upgrades and uncertain commits, corrupt rows, shared relay receipts and stale reservations, profile eligibility, final grant removal, refresh results and withdrawal. They use production repository operations.

## Manual offline CLI check

The binary built from `c2fb2de` created two isolated development stores at v4 with mutual invitations and grants. Running the new `account` command upgraded both to v5. Restart preserved the npubs, contacts and permissions. SQLite integrity checks returned OK and foreign key checks found no violations. Kind 0 publication and background refresh remained disabled.

The v4 binary rejected v5 without changing the database bytes. The new binary reopened the stores successfully and created a fresh store directly at v5. No personal profile was used and no live public publication was attempted.
