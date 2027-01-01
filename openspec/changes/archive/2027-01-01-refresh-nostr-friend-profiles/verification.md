# Verification

## Local checks

- `cargo fmt --all -- --check` and `cargo clippy --locked --all-targets --all-features -- -D warnings` passed.
- `cargo test --locked --all-targets --all-features` passed 521 tests across seven targets. Tests using loopback listeners ran outside the sandbox restriction.
- Strict OpenSpec validation passed for the change and all 14 active items before sync. The spec-driven workflow reported four completed planning artifacts and ten completed tasks.

## Runtime observations

Two isolated TUI clients and two loopback WebSocket relays on an intermediate
build showed no name traffic before opt-in or after cancelling the review.
A one-time check sent only kind 0 to both search relays, updated the public
name and created no schedule. Approving only the first relay led to one
query there, another name change and a stored deadline 24 hours later.
Restart issued no early query. Stop cleared both refresh tables. Approving
only the second relay produced an empty result and a stale cached name
across restart. The alias, grant and approved publications stayed intact.

Automated tests exercised the one-hour retry, subsequent daily delay,
SQLite contention, settings replacement failure and live Iroh delivery
while a WebSocket read stalled. Timing checks used controlled timestamps
and Tokio time. The exercise did not wait a full day, use public relays
or verify cross-network connectivity.

## Review and regression coverage

Review found that a newer unsafe event could displace a safe signed
predecessor. Profile-only and combined searches now retain the newest
safe evidence through restart. The unsafe event itself leaves only
a timestamp in memory until shutdown. A successful combined lookup or
address recheck clears a previous stale status and satisfies an enabled
schedule. Tests also cover loss of the NIP-05 badge and explicit recheck.

Replacing consent invalidates outstanding profile and combined reads,
including hidden searches. Open confirmation screens hold background
work. The TUI reserves space for cancellation even when the preview
request is still queued. Regression tests exercise these transitions,
removal and regrant, late results and shutdown.
