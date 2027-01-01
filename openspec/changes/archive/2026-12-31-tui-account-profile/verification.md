# Change 07 verification

## Profile continuity and privacy

A disposable Change 06 development profile upgraded from SQLite v3 to v4.
The account and both grant IDs remained unchanged. The local name was
NULL, publication targets were empty and the integrity check returned ok.

Signed development builds in pseudo-terminals exercised Welcome, private
name entry, restart, sharing the bare npub and linked startup. The private
launch produced no discovery traffic. Controlled DNS and a test clipboard
covered the export contents without changing the system clipboard.

## Local publication and cancellation

At 40×12 the review blocked y until the disclosure had been scrolled.
Cancellation caused no traffic. One approved EVENT reached the loopback
relay without the local name. Restart did not repeat it. The exercise
also covered refresh and stop. In ten of ten paired relay runs one
positive acknowledgement and one refusal produced Partial. After a
disconnect, stopping publication prevented a retry across restart.
Chat worked in both directions while a relay stalled. These checks
made no public writes.

With identity.lock held, exit originally took up to 4.71 seconds and
pressing y followed by Esc could still send an EVENT. After moving the
credential check off the session loop, Esc and Ctrl+C during preparation
and confirmation took 21–52 ms across four checks. No EVENT was sent
and publication remained off on restart.

## Review and checks

Independent review and follow-up checks covered split Nostr secret
prefixes, modified confirmation keys, Stop dismissal, stale documentation,
keychain waits and contention between SQLite readers and the writer.
The corrected flows keep raw transport identifiers out of Profile.
CLI arguments, environment variables and v1 frames remain unchanged.

Formatting and locked all-target, all-feature Clippy with warnings denied
passed. The corresponding test run passed 430 tests (418 library and 12
other tests). Rust 1.91.0 passed the locked offline check for all targets
and features. Strict OpenSpec validation passed 15/15 before archival.
The diff passed the whitespace check.
