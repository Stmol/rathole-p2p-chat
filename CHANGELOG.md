# Changelog

## [Unreleased]

Reliability and transport-selection work for the alpha line.

### Added

- Automatic connection recovery per contact. A failed dial or a lost connection now schedules a bounded, jittered retry instead of ending the session's attempts, so two clients reconnect after a network change, a sleep/wake cycle, or a late start without restarting either process.
- A bounded wait for relay readiness before a session's first dial. Iroh's `bind` returns before a relay has been selected, so the previous implementation dialed into a window where no relay path existed.
- Explicit `Reconnect` action in the contact context menu, which attempts immediately and clears the accumulated backoff.
- Recovery diagnostics in the contact details panel: attempt count, time to the next attempt, and the last dial error.
- Runtime transport selection from the Relays tab, with three honest modes: `auto`, `relay-only`, and `direct-only`. Changing the mode rebuilds the endpoint with the same peer ID and re-establishes contact sessions.
- Local relay configuration: the shipped relay set, per-relay enable flags, and user-added relays are stored in `relays.toml` and applied as the endpoint's relay map.
- `RATHOLE_IROH_PATH_MODE` accepts `direct-only` in addition to `auto` and `relay-only`. Existing values keep their meaning.
- `just run-direct` (alias `rd`) for a direct-only diagnostic run.
- `rathole relays` reports the stored relay configuration and the configured transport mode. It is read-only and never rewrites the configuration file.

### Changed

- The production per-attempt dial budget is ten seconds instead of five. A single attempt can legitimately need the address lookup, a relay connection attempt, and the QUIC handshake.
- The relay details panel reports configuration and the active transport mode. It no longer shows an unverified per-relay connection status.
- Failing dials and lost connections are no longer terminal for a contact session.
- `relays.toml` is at document version 2 and requires every field explicitly. Relay configuration is an internal surface with no compatibility promise, so a document whose version or shape does not match is rejected with the file path and the reason instead of being migrated, repaired, or completed with defaults. **A `relays.toml` written by an earlier build is rejected; delete it and the shipped set is stored again on the next start.**
- A relay change that would leave a relay-using mode with no enabled relay is refused, naming the mode, instead of silently substituting another relay set.

### Removed

- Best-effort fallbacks that hid configuration problems: an unreadable relay configuration no longer falls back to the shipped set, and an unusable relay URL is no longer skipped.

### Fixed

- Two clients that both failed their single startup dial could remain permanently disconnected, because neither side ever dialed again and recovery depended entirely on the remote peer.

## [0.1.0-alpha.1] - 2026-08-05

First public alpha release of Rathole.

### What this release provides

- Direct peer-to-peer connections when network conditions allow them.
- Relay connectivity when a direct path is unavailable.
- One-to-one text chat between two running clients.
- Local one-way contacts addressed by Iroh Peer ID.
- A terminal user interface with contact management, connection status, path diagnostics, and message delivery status.
- Automatic persistent device identity stored in the operating system Keychain.

### Why download it

This release is intended for real two-device testing. It does not require Rust,
Cargo, Just, development certificates, or a local build environment. Download
the archive for your platform, run the binary from a terminal, exchange Peer
IDs, and add each other as contacts.

### Known limitations

- Messages are online-only and kept in memory.
- There is no offline delivery, durable message history, account system, presence, multi-device sync, or file transfer.
- This is an alpha release and should not be treated as production software.

### macOS first launch

The macOS archive is not notarized. If Gatekeeper blocks the first launch, try
to run the binary once and allow it through System Settings → Privacy & Security
→ Open Anyway.

Do not share the device secret. Share only the public Peer ID.
