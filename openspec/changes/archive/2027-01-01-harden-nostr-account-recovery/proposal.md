## Why

Failed withdrawals, unsafe local settings and interrupted imports can compromise user control. Repeated publication writes also revalidate the entire history per relay.

## What Changes

Address review R1–R7. Pause failed stops, protect settings, isolate imports, report safe recovery categories, handle clock rollback, batch reservations and correct diagnostics.

## Capabilities

### Modified Capabilities

- nostr-discovery: stop failures, clock rollback and reservation atomicity.
- application-configuration: trusted settings paths.
- profile-storage: recoverable staging and safe errors.

## Impact

Session, TUI, local files and SQLite transactions. No schema, CLI, environment or protocol change.
