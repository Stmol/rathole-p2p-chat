# Stage 12 verification

## Independent review

The first caveman-review pass reported five findings. Two remained at
the second pass. All reported findings were addressed and the third
pass found no blockers. The fixes cover credential lifetime during
preflight, cancellation before durable withdrawal, recovery of an
unconfirmed event and safe handling of signed profile contents.

## Final automated checks

The final implementation passed these checks before archival.

- `cargo fmt --all -- --check`
- `cargo clippy --locked --all-targets --all-features -- -D warnings`
- `cargo test --locked --all-targets --all-features` with 504 passing
  tests across seven suites (489, 2, 1, 2, 6, 3 and 1).
- `git diff --check`
- `openspec validate --all --strict --no-interactive` with all 14
  items passing, including the separate contact-name proposal.

The application tests exercise both directions of partial success on a
shared relay, exact approved bytes after private edits and restart,
cancellation during credential checks, target withdrawal and stale
receipts. Profile tests cover conflicting observations, metadata and
tag preservation, CLI interaction and replay restrictions.

## Local terminal exercise

An intermediate build ran in a pseudo-terminal with two isolated
development profiles, Alice and Боб, and two loopback WebSocket relays.
The relays received no events before confirmation. Each owner approved
a public name and device list for both relays. The harness verified IDs
and signatures for all eight submissions and returned eight matching OK
responses. Both clients showed complete coverage for both kinds after
restart with no duplicate sends.

The terminal exercise used no personal profile or public relay. It
establishes local submission and restart behaviour only. Public indexing,
cross-operator replication and two-machine acceptance remain untested.
