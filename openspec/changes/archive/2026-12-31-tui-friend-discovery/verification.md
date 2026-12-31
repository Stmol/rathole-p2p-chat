# Change 08 verification

## Local discovery and chat

Signed clients ran in pseudo-terminals on one Mac with isolated development
profiles, direct-only Iroh and a loopback Nostr relay. Alice and Bob added
each other through the TUI. Checks included cancelling the destination
preview and the account review, refusing self-approval, repeating an add
and assigning a local alias. The relay observed two EVENT and five REQ
messages. All four chat messages arrived, including after restart with
discovery unavailable. No public writes were made.

## Conversion and restoration

A Change 07 build created a device-only contact. Link preserved the contact
ID, key, transcript and draft in the running session. A manual send delivered
the draft once. Suspending Bob during a send resulted in Unconfirmed
without a resend. In a separate run Carol stayed selected while a hidden
search ran and Bob sent a message. Link preserved Bob's alias, identity and
one unread message. Selecting Bob cleared the count.

After removal, replaying the old roster failed. A newer roster displayed
the restoration warning and required explicit Restore. The original contact
ID survived restart.

## Review and checks

Controlled HTTPS, WebSocket and clipboard fixtures covered address checks,
relay traffic and copying. Reassignment triggered no query for the replacement
account. Independent review and follow-up checks covered rechecking a bound
address through Add friend, identifying the original contact and address
in the warning, showing Restore for an inactive contact and the compact
footer. CLI arguments, environment variables and v1 chat frames are unchanged.

Formatting and locked all-target, all-feature Clippy with warnings denied
passed. The corresponding test run passed 447 tests (435 library and 12
other tests). Rust 1.91.0 passed the locked offline check for all targets
and features. Strict OpenSpec validation passed 15/15 before archival.
The diff passed the whitespace check.
