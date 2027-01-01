# Design

## Context

The local account is pinned to a NIP-19 npub. The application currently loads v1 contacts into both TUI and transport, then hands a ContactRepository to chat_session for edits. An invitation must reach those same paths without turning a raw peer ID into a verified account by inference.

## Goals / Non-Goals

Prove both account approval and device participation. Require independent confirmation of the author. Work offline before chat starts. No public relay, endpoint discovery, additional device enrolment, background updates, secret export or chat frame changes.

## Decisions

### Signed representation

Use [NIP-01](https://github.com/nostr-protocol/nips/blob/master/01.md) addressable kind 32187 with exactly one tag `["d","rathole/devices/v1"]`. This is a Rathole-specific format, not a standard NIP. The [kind registry](https://github.com/nostr-protocol/nips/blob/master/README.md) lists no 32187 entry at design time. [NIP-78](https://github.com/nostr-protocol/nips/blob/master/78.md) recommends owner-only retrieval of 30078, incompatible with later voluntary public sharing.

Use rust-nostr for event signing, ID and signature verification. Emit compact canonical event JSON followed by LF. Accept one such event with optional final LF, capped at 16 KiB plus LF before parsing. Check byte-identical re-encoding for outer and inner JSON. Use strict typed fields and exact tags. Report validation context without raw input. The content is a compact JSON object in this order:

- `revision` equals positive created_at in Unix seconds, so revision order matches relay replacement order.
- `expires_at` equals issued time plus seven days, using checked arithmetic. Imports require issued <= now < expiry. Stored approvals validate their signed interval without reapplying import expiry.
- `devices` contains exactly one object with canonical `peer_id` and `consent`. Consent is the lowercase hex Iroh signature of UTF-8 bytes `rathole/device-consent/v1\n<npub>\n<peer-id>` without a trailing newline. Use Iroh sign and verify. The consent binds the account and device independent of issue time so the account can renew a roster offline. Refuse noncanonical endpoints and duplicates.

Persist the owner's latest verified public event in `roster.json` before output, check local account and endpoint on reload, reuse the event within the same second and reject clock rollback. Keep the signer in the application signing path only. Inspection verifies without bootstrap. Acceptance validates input and expected npub before profile mutations. Do not log event content.

### Contact state and concurrency

Keep public evidence in a bounded versioned `friends.json` with at most 256 records, each with a verified signed event and local active/removed decision. Check the full document on load. Reject local IDs, duplicate accounts and competing active grants including v1 contacts. Treat identical active approvals as idempotent and reject older or same-revision conflicts by event ID. A removed contact requires a newer explicit approval. Keep the highest event as a tombstone. Existing accounts accept renewals for the same endpoint only in this phase.

Compose a single effective contact list via a repository wrapping the existing v1 repository. Track verified account associations in memory without serialising them to v1. Changes to ordinary contacts write only v1. Removal of an approved account writes only the signed contact store. Reject an edit spanning both stores. Reuse the current authenticated Iroh session lifecycle including transport rebuild and cleanup. Display the full verified account in contact details. Test removal even during connection attempts.

Use a separate nonblocking exclusive profile lock for the entire TUI session including shutdown and for offline mutations. Keep the short identity lock for concurrent account inspection. Write public documents through a common synced temporary file and atomic replacement, followed by parent sync on Unix. Surface I/O errors. Avoid importing during a live session because updating two independent process snapshots would lose decisions.

If parent-directory sync fails after replacement, the new document is already visible. Report uncertain crash durability and apply the withdrawal to the live allowlist and UI. A failure before replacement must leave the active permission unchanged. Exercise both outcomes separately from transport cleanup failures.

### Review decisions

- Check freshness before opening the profile and again when applying an approval after keychain access and reading the current permissions. A delayed unlock must never extend the import window.
- On Unix, repeat parent-directory sync before reporting success for an identical active approval or same-second roster reuse. An earlier failed sync leaves the replacement visible without guaranteeing durability.
- On short terminals, contact details must scroll far enough to read both complete identifiers and connection information, including wrapped lines.
- A new development identity uses an isolated HOME. Removing only the device key and public pin would leave a conflicting owner roster and inherited contact permissions.

### Implementation boundaries

The lead owns `src/invitation.rs`, CLI, application entry, signing bootstrap, profile lock and shared public document writer. The contacts developer owns `src/storage/friends.rs`, domain contact metadata, chat-session integration and TUI. A verified event exposes account, peer ID, revision, event ID and canonical JSON. Only a fresh verified import with matching expected npub can be accepted. Storage reverification never confers fresh import authority.

## Risks / Trade-offs

- A valid signature does not identify a human → confirm the complete npub by an independent trusted channel.
- Private invitations can be forwarded → disclose public contents and avoid including secrets or chat history.
- Local deletion or rollback of all state erases remembered revisions → only locally retained evidence protects against downgrade. A clock ahead of the recipient delays acceptance.
- A custom kind may later collide → require the exact application tag and versioned content.

## Migration Plan

Absent new documents mean no previous issuance or approvals. Existing v1 contacts remain device-only. Older clients ignore account contacts and retain their existing device-only permissions.
