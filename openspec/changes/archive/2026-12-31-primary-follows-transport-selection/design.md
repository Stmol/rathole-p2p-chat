# Design

## Context

Iroh 1.7.0 applies a peer's selected route across connections in `remote_state.rs` (`apply_selected_path`). Several connections can report a selected path at once. A connection can remain open without a selected path and loss of selection need not produce an event. The session checks both path events and periodic snapshots.

## Goals / Non-Goals

**Goals**

- Keep the logical session connected when a primary closes naturally and a usable standby exists. Explicit reconnect and retirement of an unhealthy primary discard the alternatives.
- A connection that stopped carrying data without closing cannot block recovery.
- Every decision is driven by a fact the transport reports, not by a timeout guessing at liveness.

**Non-Goals**

- Choosing or steering a transport path; that stays Iroh's decision.
- Fixing relay unreliability or stale address records inside Iroh (see the proposal's Impact and `PLAN.md` §15 point F).
- Changing the external state machine, delivery semantics, or the wire protocol.

## Decisions

**Simultaneous dials and peer restarts.** An endpoint-local counter orders the start of each incoming handshake and attachment of each authenticated connection. Overlapping handshakes use the deterministic ID tie-break. An inbound handshake that started after the current primary attached can indicate a peer restart even if the primary still reports a selected path. After authentication and authorization, promote that fresh connection, release obsolete candidates and give the previous primary only inbound grace. Keep each active exchange tied to its original connection and deadline, including stall detection.

**Opposite dials.** One peer can observe a redial while the other observes overlapping attempts. The order of local TLS completion and inbound attachment cannot resolve the difference. There is no `LateDial` promotion. For overlapping attempts prefer the lower EndpointId's outbound connection and the higher EndpointId's inbound connection. Only the lower EndpointId runs the duplicate release timer. At the higher EndpointId an opposite-direction duplicate goes into the single standby slot as `peer_selection` in every mode. There is no local expiry or early release on a direct path. The lower peer may close either connection. Losing the standby leaves the primary alone. Losing the primary promotes the live standby.

**Path-driven promotion.** A selected candidate replaces a primary without a selected path. Keep a working primary if both have a selection. Transport confirmation on an outbound attempt waits for QUIC HANDSHAKE_DONE inside the original dial budget. It cannot prove application readiness. See `PLAN.md` §17 for the observed race and verification.

**Decide: re-read on a fixed tick instead of subscribing to a path stream for this purpose.** `Connection::paths_stream()` would react faster, but it adds a second subscription per connection, and the loss rule needs a timer anyway. One tick drives both the promotion backstop and loss detection, and it cannot be missed.

**Path loss after a port change.** In the alternating restart runs in `PLAN.md` §18, a peer exchanged text and a receipt at 16,654 ms but retired its primary at 20,026 ms while selection was missing. A periodic path snapshot alone cannot distinguish that connection from one that has stopped receiving traffic.

**Evidence for the loss timer.** Every primary assignment, including promotion, starts a new 15-second window and captures that connection's own decoded receive counters. Refresh the window on a selected path on the primary or standby, or on growth in any current-primary ACK, PATH_ACK, STREAM or PING count since its previous sample. This includes keepalive acknowledgements during idle chat. Previously observed counts, raw UDP byte growth before decoding, and received frames on standby or draining connections do not count as primary progress. Check for expiry only after sampling, and only when elapsed time exceeds the window.

**Scope of the evidence.** Frame progress only postpones `session_path_lost`. It supplies no path kind or address. Keep missing diagnostics unknown, maintain the independent stall check and original delivery deadline, and require a matching application receipt for `Delivered`.

**Promotion and exchange ownership.** Both timed standby and `peer_selection` can be promoted. For `path_selected`, apply the ordinary duplicate rule to the previous primary. For `primary_closed`, remove the closed primary first. For `peer_redial`, release the existing standby and allow only bounded inbound grace on the previous primary. Neither old connection can be promoted. Only the current primary opens new outbound streams. An exchange stays bound to its original connection and deadline, even when that connection closes before a receipt arrives. Never replay it.

**Close ordering.** A failed stream can observe a connection close before the monitor. When the transport already reports closure, apply the same primary-loss rule in either order. If an unknown outcome instead requires retiring a still-open primary, release standby and schedule recovery. Neither case retries the interrupted message.

**Explicit recovery.** A manual reconnect releases standby and drains the primary. Clear backoff and start a dial immediately unless one is already in flight.

## Risks / Trade-offs

- **A promotion between the attach of a new primary and the transport selecting it** could trade connections once before settling → the tick is two seconds against a selection that happens within milliseconds in practice, a regression test covers the stable case, and the outcome is self-correcting because both connections reach the same peer.
- A third-party peer may never close either duplicate. The higher EndpointId can then keep one standby for the session lifetime. A second local timer could close the only connection the peer kept. The count limit, displacement, retirement, explicit reconnect and shutdown still apply.
- **A tick every two seconds per session** → cheap for the contact counts this application supports, and configurable.
- Keepalives can continue while a particular message has no receipt. The delivery deadline still bounds that exchange. With no selection and no decoded progress, the next health check after the window starts recovery even if the transport has not closed.

## Migration Plan

No stored data, protocol, or configuration changes. The behaviour is additive at runtime; reverting the commit restores the previous selection rule without touching state on disk.

## Open Questions

None that affect the specs, the approach, or the tasks. The windows are configuration and can be tuned from the acceptance run without changing any requirement.
