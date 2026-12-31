## Why

A paired run on 2026-09-28 (19:45–19:48) reproduced the reported failure with the Iroh trace enabled and showed that the application, not the transport, was the reason the session did not recover.

One peer was restarted with `ctrl+c`. The peer that stayed up kept its old connection as its primary for **51 seconds** and never noticed that the other side was gone: Iroh had not closed the connection, and its relay path stayed marked available. During that window the restarted peer's first new connection was closed on arrival because it was not the preferred connection and the primary's last known path was still a direct one. Iroh, meanwhile, had already moved its selected path to the new connection — a fact the application did not read. Messages failed in both directions until the process was closed.

Two further facts came out of the same run:

- A connection can stop owning the selected path without ever closing, and losing the selection publishes no path event on the connection that lost it. Waiting for `ConnectionClosed` therefore blocks recovery indefinitely, and the session only dials when it has no primary.
- A direct-path snapshot can belong to a connection the transport has already abandoned, so the retention gate added in the `standby-connection-hold` change could discard the only remaining connection at exactly the moment it was needed.

This change extends the same capability as the still-active `standby-connection-hold` change: it keeps the retained candidate, and adds what the session must do with it.

## What Changes

- The session's primary follows the transport: when Iroh moves the selected path to a retained candidate, that connection becomes primary and the previous primary becomes a candidate. No new handshake and no new logical session.
- Closing the primary while a live candidate exists promotes the candidate instead of tearing the session down.
- A session can carry traffic while Iroh reports no selected path. Record `session_path_lost` only after more than 15 seconds without either a selected primary or standby path or an increase in decoded ACK, PATH_ACK, STREAM or PING frame counts on the current primary. Start a fresh observation window on every primary assignment.
- Keep an unobserved path unknown. Transport progress does not establish message delivery or extend a delivery deadline.
- The session re-reads its connections' selected paths on a fixed period, because Iroh publishes a path event only on the connection that gains the selection.
- For overlapping opposite dials, only the lower EndpointId times duplicate release. The higher EndpointId keeps one promotable alternative pending the peer's selection. Local TLS completion order cannot distinguish a restart from an overlap.
- A fresh authenticated inbound redial supersedes the old pair. Only the new primary opens outgoing streams. No connection in the superseded pair can return as primary.
- Timed Auto candidates use the full hold or direct-path grace described in `standby-connection-hold`.
- An explicit reconnect retires the primary, releases standby and bypasses backoff. An existing dial continues without spawning another.
- New diagnostics: `peer_connection_promoted`, `peer_connection_promotion_ambiguous`, `session_path_lost`, and `hold_kind` on `peer_connection_standby`.
- Unchanged: the wire protocol, contact and relay storage, the TUI, the externally visible connection states, and the rule that a message with an unknown outcome is never re-sent.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `nonblocking-direct-path-upgrade` covers selection, recovery after sustained absence of both selection and decoded frame progress, and promotion of a live standby when the primary closes.

## Impact

- `src/network/chat/session.rs`: primary selection becomes a runtime decision driven by the transport's selection; the session actor gains a health tick, a path-loss rule, and promotion paths.
- `src/network/chat/mod.rs`, `src/network/chat/path_diagnostics.rs`, `src/network/chat/transport.rs`: new windows, a selected-path predicate, and a test-only primary-drop hook.
- Cost: one extra wake-up per session every two seconds, and a health check that reads a path snapshot per connection.
- No change to the wire protocol, stored documents, CLI, environment variables, or the TUI.
