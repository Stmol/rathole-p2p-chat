# Tasks

## 1. Signed roster and local access (lead)

- [x] 1.1 Implement bounded, canonical invitation signing and verification via rust-nostr and Iroh. Test both signatures, exact scope and schema, malformed input, size limits and time boundaries.
- [x] 1.2 Implement exclusive profile mutation, durable public document writes and owner roster issuance. Test restart, clock rollback and lock contention. Document storage and signing boundaries in architecture and development guides.

## 2. Verified contacts (contacts developer)

- [x] 2.1 Compose the signed friends repository with unchanged v1 contacts. Test reload, tombstones, replay and ownership conflicts, corrupt data and preservation of unrelated records.
- [x] 2.2 Show the approved association in contact details and support authenticated chat and persistent removal. Test TUI details and session permissions including removal during connection attempts. Document effective permissions.

## 3. CLI and integration (lead)

- [x] 3.1 Connect the invite CLI, repository and TUI startup. Exercise create, inspect, rejection and mutual approval in isolated dev profiles. Document private exchange, import limits and commands in README and CHANGELOG.
- [x] 3.2 Verify two approved profiles can exchange actual messages. Review secret handling, persistence, adversarial input and compatibility. Run formatting, Clippy, tests and strict OpenSpec validation.

## 4. Review corrections

- [x] 4.1 Recheck import validity at approval after profile access. Test expiry between confirmation and granting permission.
- [x] 4.2 Retry parent sync for identical approvals and roster reuse. Check both retry paths and verify the isolated development HOME instructions.
- [x] 4.3 Make wrapped contact details reachable in short windows. Verify scrolling and full identity visibility.

## Workflow follow-up

- Sync and archive after review, then validate the resulting specs.
