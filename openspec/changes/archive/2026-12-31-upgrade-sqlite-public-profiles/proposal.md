## Why

SQLite v4 binds publication to a single owner roster and keys each target by relay alone. Stage 11 needs an offline upgrade before signed names can be stored without extending existing permission to disclose device IDs or profile metadata.

## What Changes

- Verify and upgrade v4 under the existing locks. Keep older upgrade and adoption paths working and create fresh stores at v5. Older clients cannot open v5.
- Preserve every prior decision and assign all legacy publication state exclusively to kind 32187. Start kind 0 publication and background refresh disabled.
- Persist and validate signed profiles, independent per-kind approvals and destinations, and per-contact refresh results and eligibility. Keep local names, aliases and verification evidence separate.
- Keep existing roster operations working. Add no profile sends, fetches, scheduler, search, relay defaults, CLI or TUI features.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `sqlite-storage`: require verified v5 conversion and durable, independently scoped public profile decisions.

## Impact

Affects the SQLite schema, snapshots, adoption, upgrade and discovery repository, existing roster reservation consumers, tests and upgrade guidance. Reuse locked Rust dependencies and existing credentials. No change to v1 CBOR, contact documents, peer IDs, CLI or environment contracts.
