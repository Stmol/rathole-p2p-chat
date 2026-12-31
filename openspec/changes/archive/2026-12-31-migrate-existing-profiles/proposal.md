# Proposal

## Why

Change 02 introduces a standalone SQLite repository while runtime permissions and public account evidence still span separate files. Fresh and existing profiles need a single verified source of truth that survives interrupted adoption without restoring stale grants or changing device authority.

## What Changes

- Depend on completed, verified `introduce-sqlite-storage` (Change 02). Review the final repository contract before starting Change 03.
- Adopt `rathole.db` under the selected profile data directory. Verify existing credentials, preserve a restricted backup of validated public documents and compare reopened role, proofs, decisions and effective permissions before switching.
- Coordinate account inspection, bootstrap and migration across processes. Recover recognized interruptions and reject damaged or ambiguous state without recreating credentials.
- Route current application operations through the adopted database. Keep settings, diagnostics, private keys, CLI, environment, peer text, contacts v1 input and chat protocol contracts unchanged.

## Capabilities

### New Capabilities

- `profile-storage`: Verified adoption, recovery and exclusive authority for public identity and contact state across launches.

### Modified Capabilities

- `nostr-account`: Verify continuity against the legacy marker before adoption and the persisted database pin afterwards, including interrupted first use.

## Impact

Touches storage, application startup and chat edits, invitations, device commands, discovery, tests, operational documentation and the changelog. Older binaries cannot safely operate on an adopted profile. Document downgrade restrictions and preserve public originals offline. No local contact upgrades, relay policy changes or persistent chat history.
