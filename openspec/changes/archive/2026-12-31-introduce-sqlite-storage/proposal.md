# Proposal

## Why

Device contacts and approved rosters currently live in separate documents. Before migrating profiles, Change 02 of the storage plan needs to prove that a single SQLite transaction can preserve public evidence and local permissions together across failures.

## What Changes

- Add a standalone versioned SQLite repository for public account state, device contacts, signed rosters, withdrawals and local permission decisions.
- Verify stored evidence and enforce one active owner per authenticated endpoint, including across device-only and account grants.
- Exercise creation, contention, rollback, corruption and restart on disposable databases.
- Leave both runtime profiles and all existing files authoritative. Change 03 owns migration, credential checks and cutover.

## Capabilities

### New Capabilities

- `sqlite-storage`: Atomic persistence and verified recovery of public identity and contact decisions.

### Modified Capabilities

## Impact

The Rust storage layer, its tests and dependency lock gain bundled SQLite through `rusqlite` 0.44.0. Builds need a compatible C toolchain. No command, environment variable, wire format, legacy document, transport policy or secret store changes.
