# Verification

## 1.1 Native build and compiler compatibility

- `cargo build --locked --offline --bin rathole` passed on aarch64-apple-darwin with Rust 1.97.1 and Apple Clang 21.0.0 after adding the dependency. This checks native compilation at dependency integration time.
- `cargo tree --locked --offline -i rusqlite -e features` confirmed bundled SQLite and limits. The locked host dependency tree uses rusqlite 0.44.0 and libsqlite3-sys 0.41.0. Their packaged manifests declare Rust 1.89.0 and 1.88.0 respectively. No package in that subtree declaring a minimum required more than 1.91. Some transitive packages omit that field.
- `rustup run 1.91.0 cargo check --offline --locked --all-targets --all-features` passed for the project in an isolated `RUSTUP_HOME` on aarch64-apple-darwin. This verifies compilation checks for the host at the project MSRV. It does not exercise other platforms or run tests.

## 3.3 Runtime isolation and review

- The initial run passed 11 SQLite tests and 339 tests across the full suite. Formatting, Clippy and the Rust 1.91 compilation check passed before independent review.
- After `cargo build --offline --locked --bin rathole`, two disposable development profiles with separate homes exercised `account`, `invite create` and `invite accept`. Repeated account output matched. Public account markers, the issuer's roster.json and the recipient's friends.json remained file-backed. Neither profile created rathole.db.
- Source inspection found no runtime consumer of the standalone SQLite repository in either profile. Normal-profile verification used code review and tests without accessing real OS keychain credentials.
- Review covered file creation, SQLite sidecars, bound SQL values, error reporting and separation of public proofs from secrets. Independent review identified three issues in the initial implementation involving reserved SQLite filenames, stale edits after removal and environment-driven process tests. The initial test counts precede fixes for these findings.

## 3.4 Final verification

All three findings were corrected. Independent re-review reported no further findings.

- `cargo fmt --all -- --check` and `cargo clippy --locked --all-targets --all-features -- -D warnings` passed.
- `cargo test --locked --all-targets --all-features --quiet` passed 340 tests, including 12 SQLite tests.
- `cargo check --offline --locked --all-targets --all-features` passed again on Rust 1.91.0 on the same host.
- `openspec validate --all --strict --no-interactive` passed all 11 items before sync. `git diff --check` passed.
