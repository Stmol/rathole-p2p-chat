# Proposal

## Why

Rathole reads transport mode separately for startup and relay inspection. The Relays tab saves relay edits but loses mode changes on exit, and a stored empty list can be mistaken for first use. A single validated settings document will give users predictable restarts before application data moves to SQLite.

## What Changes

- Make a profile-specific `config.toml` v1 the only writable settings document. Persist the selected Iroh mode and complete relay policy, including disabled rows, their origin and the built-in set revision.
- Read existing internal `relays.toml` v2 when introducing the new document. Reject incompatible or malformed input without replacing it or reintroducing defaults.
- Share resolution between read-only `rathole relays` and chat startup. Keep environment overrides temporary. Use the existing Relays tab to persist mode changes on launches without a mode override and explain that saved direct-only mode advertises on the LAN on subsequent launches.
- Explain in the Relays tab and `rathole relays` that enabled rows define this device's home relay candidates. Disabling a relay does not block connections to it as a peer's home relay. Direct-only disables chat relaying without guaranteeing LAN isolation.
- Validate edits before saving, replace the whole document durably and report the actual outcome of transport replacement and recovery.

## Capabilities

### New Capabilities

- `application-configuration` — profile selection for settings, strict transport preferences, precedence, legacy adoption and consistent live edits.

### Modified Capabilities

None. Existing relay URL, diagnostics, direct-only disclosure and chat delivery requirements continue to apply.

## Impact

Stage 01 affects storage paths and the relay repository, application startup and inspection, chat session orchestration, messages in the existing Relays tab, tests and user documentation. Reuse existing dependencies. Older binaries ignore saved mode and may read stale relay policy. Document this downgrade risk.

Add a one-byte `config.initialized` marker in the data directory so losing settings cannot silently restore obsolete relay choices.

No change to CLI syntax, documented environment contracts, contact or identity formats, wire protocol or authorization. SQLite, profile data import, Nostr relay selection and publication, logging preferences, UI presets and a dedicated settings screen are outside this change.
