# Tasks

## 1. Account identity and storage

- [x] 1.1 Add compatible dependencies and typed public account identity. Test canonical npub encoding, invalid inputs and stable development derivation.
- [x] 1.2 Implement locked profile bootstrap, separate keychain storage and atomic account marker. Test reuse, upgrade, missing or replaced keys, corrupt markers and interrupted creation with isolated stores. Document storage and recovery limits in development and architecture guides.

## 2. User access

- [x] 2.1 Connect real startup and the offline account command. Exercise concurrent CLI launches with an isolated development home and check exact output and preserved device identity.
- [x] 2.2 Show both identifiers in a reachable identity view. Verify rendering and reopening in TUI tests and document the new command and view in README and CHANGELOG.

## 3. Integration

- [x] 3.1 Review the diff for secret exposure and compatibility. Run repository formatting, Clippy, tests and strict OpenSpec validation.

## Workflow follow-up

- Sync and archive after review, then validate the resulting specs.
