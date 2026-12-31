## Why

A paired run on 2026-09-28 left one peer unable to attempt a direct path at all. Two peers dialed each other; each side kept the connection the deterministic `is_preferred` rule selected and closed the other one immediately. Iroh starts QUIC NAT traversal only from the client side of a connection, so the peer whose own dial lost that race owned no client-side connection and could not run a traversal round. That session stayed on the relay for 39.9 seconds, and the message sent during the window failed with `timed out` after the 30-second delivery deadline. In an earlier session between the same peers the roles were reversed and the direct path appeared after 2.4 seconds.

Closing the losing connection can remove the second peer's ability to punch. Opposite dials also create a selection race when each peer times out a different connection. One primary opens new outgoing streams while the session retains at most one promotable alternative.

## What Changes

- Only the lower EndpointId times the release of opposite dials. The higher EndpointId retains one opposite-direction standby pending peer selection in every mode, without a local deadline.
- A candidate accepts incoming streams and finishes outstanding exchanges. Only the primary opens new outgoing streams.
- Only Auto uses a timed NAT candidate. A direct primary permits release after grace. Single-transport modes instead give a superseded connection inbound-only grace when peer selection does not apply.
- Both standby kinds share one slot. A fresh peer redial supersedes the whole previous pair and gives the former primary only inbound grace.
- The retention window is part of the transport configuration, so tests can shorten it without changing the production value.
- `peer_connection_standby` records `hold_kind` and includes `hold_ms` only for timed candidates. Explicit releases record a reason.
- Unchanged: the deterministic primary selection, the externally visible `Connecting`/`Connected`/`Not connected` states, the wire protocol, contact and relay storage, delivery semantics, and the temporary Iroh trace file beside the application log.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `nonblocking-direct-path-upgrade` covers timed NAT traversal and selection of opposite dials. Both use a single standby slot.

## Impact

- `src/network/chat/session.rs` manages a standby slot with an optional deadline, a release path and a timer branch for timed retention.
- `src/network/chat/mod.rs`: new `STANDBY_CONNECTION_HOLD` and `MAX_STANDBY_CONNECTIONS_PER_PEER` constants and a `standby_hold` field on `ChatTransportConfig`.
- `src/network/chat/transport.rs`: test-only counters and an override so the retention path is reachable on a loopback endpoint that has no relay.
- A contact may keep one extra promotable connection for the session lifetime if the other peer never resolves the duplicate. Draining exchanges have a separate lifecycle.
- No change to the wire protocol, stored documents, CLI, environment variables, or the TUI.
