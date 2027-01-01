# Tasks

## 1. Signed profile preparation

- [x] 1.1 Resolve and sign bounded kind 0 updates. Test empty, conflicting, incomplete, malformed and unavailable sources, later timestamps and preservation of fields and tags.
- [x] 1.2 Protect known metadata on the explicit CLI path. Test both publication orders, including NIP-05 mismatch and empty destinations.

## 2. Application publication

- [x] 2.1 Bind combined review and atomic approval to current owner, selection, signed state and policy. Test cancellation, stale choices and preparation failure.
- [x] 2.2 Drive per-kind status, dispatch, retry and stop. Test exact signed bytes, shared relay, partial success in both directions, restart, private edits and target withdrawal. Document recovery in docs/development.md.

## 3. Interactive review

- [x] 3.1 Implement independent, initially unchecked choices and disclosed reads, public draft and full confirmation. Test keyboard operation, narrow layouts and linked role restrictions.
- [x] 3.2 Present separate outcomes and stop controls. Test status and cancellation, update README, architecture guidance and changelog.

## 4. Integration

- [x] 4.1 Exercise the integrated flow against disposable local relays, independently review the diff, resolve findings and pass format, strict Clippy, locked full tests and strict OpenSpec validation.

## Workflow follow-up

- Sync the reviewed delta, archive and verify the resulting specifications before the authorised stage commit.
