# Tasks

## 1. Read signed names during lookup

- [x] 1.1 Request both event kinds on the approved set within the existing deadline. Exercise npub, nprofile, NIP-05, cancellation, insufficient capacity and roster-only fallback on local fixtures. Document budget and disclosure in docs/development.md.
- [x] 1.2 Select the latest authenticated profile independently of the address check. Test display-only, missing, unsafe, conflicting, stale, future and incomplete profiles against direct roster lookup and strict address verification. Verify CLI coverage remains unchanged.

## 2. Carry eligible names into chat

- [x] 2.1 Store a candidate profile atomically with approval or conversion and update active friends from authorised searches. Test cancellation, conversion, repeat lookup, removal of name fields, alias preservation, grants and restart against disposable SQLite profiles.
- [x] 2.2 Reconcile contact views and badge eligibility from committed snapshots, including failed writes. Exercise address loss, explicit recheck and reassignment without altering the pinned key or existing conversations. Update docs/architecture.md to reflect ownership.

## 3. Present names and verification independently

- [x] 3.1 Show public names in review and details, disclose the combined refresh and apply one label policy across contact views. Test duplicate names, compact layouts, alias priority, address-like names, unread counts and the stable device fallback with rendered controls. Update README.md and CHANGELOG.md.

## 4. Integration verification

- [x] 4.1 Exercise the combined lookup, review, approval and rename path with isolated local clients and relays. Inspect the final diff for terminal safety, stale results, disclosure and access changes. Record observed results and limits.
- [x] 4.2 Run the repository formatting, Clippy and test gates. Check the OpenSpec artifact graph, task count and strict validation.

## Workflow follow-up

- Sync both capability deltas, archive the completed change and repeat strict validation after review.
