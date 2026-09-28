## Why

A paired run on 2026-09-28 left one peer unable to attempt a direct path at all. Two peers dialed each other; each side kept the connection the deterministic `is_preferred` rule selected and closed the other one immediately. Iroh starts QUIC NAT traversal only from the client side of a connection, so the peer whose own dial lost that race owned no client-side connection and could not run a traversal round. That session stayed on the relay for 39.9 seconds, and the message sent during the window failed with `timed out` after the 30-second delivery deadline. In an earlier session between the same peers the roles were reversed and the direct path appeared after 2.4 seconds.

Closing the losing connection is what removes the second peer's ability to punch. The transport already keeps exactly one connection for message traffic, and that must not change; what is missing is a bounded window in which the losing connection survives as a candidate.

## What Changes

- A contact session retains the connection that lost the primary selection as a direct-path candidate for a bounded window instead of closing it immediately.
- The candidate carries no message streams. It keeps its inbound accept loop, so it remains a usable path rather than a half-open socket.
- The candidate is released on the first of: the preferred path becoming direct, the hold window expiring, displacement by a newer candidate, the connection closing, or the session shutting down.
- Candidates are retained only where a direct path is still possible: the configured mode must include both relays and direct IP, and the preferred connection must not already be direct. At most one candidate per contact.
- The retention window is part of the transport configuration, so tests can shorten it without changing the production value.
- New diagnostics: `peer_connection_standby` when a candidate is retained (with `hold_ms`) and `peer_connection_standby_released` when it is released (with `reason`).
- Unchanged: the deterministic primary selection, the externally visible `Connecting`/`Connected`/`Not connected` states, the wire protocol, contact and relay storage, delivery semantics, and the temporary Iroh trace file beside the application log.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `nonblocking-direct-path-upgrade`: adds a requirement that a session retain a non-preferred connection while a direct path is still possible, so that both peers can run the transport's NAT-traversal attempt, without changing which connection carries message traffic.

## Impact

- `src/network/chat/session.rs`: connection-slot bookkeeping gains a standby set with a hold deadline, a release path, and a timer branch in the session actor's select loop.
- `src/network/chat/mod.rs`: new `STANDBY_CONNECTION_HOLD` and `MAX_STANDBY_CONNECTIONS_PER_PEER` constants and a `standby_hold` field on `ChatTransportConfig`.
- `src/network/chat/transport.rs`: test-only counters and an override so the retention path is reachable on a loopback endpoint that has no relay.
- Cost: while a candidate is retained, a contact holds two live Iroh connections instead of one, for at most the hold window.
- No change to the wire protocol, stored documents, CLI, environment variables, or the TUI.
