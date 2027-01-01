# Change 06 verification

## Profile continuity

The storage and profile checks passed 43/43. A separate exercise used
signed builds on one Mac with isolated home directories. A change 05
profile started with two grants. Read-only `rathole relays` left the
checked files' SHA-256 digests unchanged. After upgrade, the account and
both grant IDs matched the originals. The saved TOML version was 2 and
SQLite user version was 3. The integrity check returned ok, the foreign
key check found no violations and publication_targets contained zero rows.

## Single-relay CLI

Two disposable profiles used a loopback WebSocket relay. Three EVENT
submissions exercised a matching positive OK, an explicit rejection and
a disconnect before OK. Only the first confirmed publication. Four REQ
exchanges covered a signed roster with matching EOSE, an empty result,
refusal and a disconnect. The successful lookup was checked against the
requested author, event kind and scope, event ID, revision and device list.
The CLI dispatch path parses only the supplied relay for each command.
It does not load a list of fallback destinations or schedule retries.

## Chat during a discovery outage

Two signed clients ran in separate pseudo-terminals in direct-only mode
on the same Mac. A concurrent, separate CLI lookup against
`ws://127.0.0.1:1` failed without creating a profile. Across the run,
including Bob's restart, all four messages reached Delivered and the
receiving screens showed each once.

This exercise covers a failed CLI process alongside live chat. It does
not exercise a discovery screen inside the running TUI. Retry and restart
coverage belongs to the application publication tests. No public event
was sent in these checks. Earlier public read probes and the historical
two-Mac Primal observation are recorded separately in PLAN.md §22.

## Review and final checks

Two independent reviews and follow-up reviews found no outstanding issues
after corrections. Acceptance, linking, conversion and CLI add now check
for newer evidence. Regression coverage includes re-signing the same
event ID, identical reviews and cancelling address refresh after removal.
Publication fixes cover reservation overflow, checking both policies on
re-enable, per-target cancellation and attempt checksums. Malformed
settings remain isolated from explicit CLI operations. The local CLI
exercise passed again after corrections.

Formatting and locked all-target, all-feature Clippy with warnings denied
passed. The corresponding test run passed 407 tests (396 plus 11).
Rust 1.91.0 passed the locked offline check for all targets and features.
Strict OpenSpec validation passed 14/14 before archival. The diff passed
the whitespace check.
