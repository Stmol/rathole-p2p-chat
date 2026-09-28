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
- Every launch captures Iroh's internal tracing events — path lifecycle, NAT-traversal rounds, relay status, and relay throttling notices — into a trace file beside the application log (`<log>.trace.log`). Startup prints both paths.
- `RATHOLE_TRACE_FILTER` overrides the captured trace targets and levels using `target=level` syntax. The default captures `iroh::_events` at debug level and warnings from Iroh's relay and QUIC layers.
- `incoming_connection_failed` records the transport-level remote address of the rejected handshake, so an unauthenticated inbound connection can be attributed without an established peer identity.
- A contact session retains the connection that lost the deterministic primary selection as a direct-path candidate for one minute. Iroh starts NAT traversal only from a client-side connection, so previously the peer that lost the selection could never attempt a direct path and stayed on the relay until the other side punched. The candidate carries no messages, is released as soon as the preferred path is direct, when the window expires, when the session ends, or when the connection closes, and is only retained in a mode that configures both relays and direct IP.

### Changed

- The production per-attempt dial budget is ten seconds instead of five. A single attempt can legitimately need the address lookup, a relay connection attempt, and the QUIC handshake.
- The relay details panel reports configuration and the active transport mode. It no longer shows an unverified per-relay connection status.
- Failing dials and lost connections are no longer terminal for a contact session.
- `relays.toml` is at document version 2 and requires every field explicitly. Relay configuration is an internal surface with no compatibility promise, so a document whose version or shape does not match is rejected with the file path and the reason instead of being migrated, repaired, or completed with defaults. **A `relays.toml` written by an earlier build is rejected; delete it and the shipped set is stored again on the next start.**
- A relay change that would leave a relay-using mode with no enabled relay is refused, naming the mode, instead of silently substituting another relay set.
- The chat transport documentation no longer claims that a relay-backed connection is immediately usable for delivery. A relay path is ready for message admission, but a selected relay path is not evidence that the relay is currently forwarding data; an impaired relay path surfaces as a delivery timeout because a message with an unknown outcome is never re-sent.
- The Iroh transport dependency is 1.2.0 instead of 1.0.3. This brings the relay rate-limiting notice, corrected behaviour while a relay connection is reconnecting, and the 1.3.0 QUIC multipath fixes. No wire-protocol, storage, or user-interface change is involved.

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
