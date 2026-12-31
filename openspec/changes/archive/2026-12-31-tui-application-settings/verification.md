# Change 09 verification

## Mixed settings and restart

Two signed clients ran repeatedly in pseudo-terminals on one Mac with
isolated development profiles, direct-only Iroh and two loopback Nostr
relays. We checked TOML v2 after each save. Both flags started off on a
new row. We exercised cancellation, an empty search list and a preview
showing only the second destination. The Iroh editor rejected a typed URL
with a query. An accepted path persisted without its marker appearing in
terminal output, JSONL or trace logs.

After a dropped submission with retries enabled, disabling Publish showed
the warning. Re-enabling it produced no repeat submission over more than
eight seconds and across two restarts with and without a mode override.
The profile retained the disabled Iroh row and the Nostr row removal.
The first relay observed three EVENT messages (two OK and one intentional
disconnect), two REQ and two EOSE. The second observed no traffic.
All ten direct_ip messages received receipts. No public writes were made.

## Review and checks

Runtime tests covered replacement bind failure, rollback and late OK.
Independent review and follow-up checks covered stale Profile previews,
Action debug redaction and publication pauses after reservation failure or
external settings changes. Stop remains available while paused and Next
retry is hidden. CLI flags, environment contracts and v1 chat frames remain
unchanged.

Formatting and locked all-target, all-feature Clippy with warnings denied
passed. The corresponding test run passed 462 tests (450 library and 12
other tests). Rust 1.91.0 passed the locked offline check for all targets
and features. Strict OpenSpec validation passed 14/14 before archival.
The diff passed the whitespace check.
