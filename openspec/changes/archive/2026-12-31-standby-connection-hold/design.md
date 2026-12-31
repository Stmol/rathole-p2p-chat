# Design

## Context

See `proposal.md` — Why. Two facts about the current implementation decide the shape of this change:

- The session actor (`src/network/chat/session.rs`) already distinguishes the selected primary connection from connections it no longer uses, and already has a `draining` path that stops the accept loop and closes a connection once its active streams finish. It also has a select loop with a scheduled-deadline branch for dial recovery.
- Iroh runs QUIC NAT traversal per remote endpoint, on the client-side connection with the lowest connection id, and opens a successfully punched path on every other connection to the same remote. Nothing in the application selects or observes that round; the application only decides whether a client-side connection still exists.

## Goals / Non-Goals

**Goals**

- Both peers of a session can run a NAT-traversal attempt for as long as their session is not already direct.
- Bound standby count to one per session. Give NAT candidates a deadline and record the reason for retention in JSONL.
- The connection that carries messages, the reported state, and every delivery rule stay exactly as they are.

**Non-Goals**

- Choosing or steering a transport path. Path selection remains Iroh's.
- Making the relay path faster or more reliable. The trace file added alongside this change is how that class of problem is investigated.
- Maintaining promotable NAT candidates in single-transport modes.
- Persisting anything: a candidate is runtime state and is never stored.

## Decisions

**Reuse an authenticated connection.** Keeping the existing duplicate avoids a second schedule of dials, backoff and authorization for NAT traversal.

**Opposite dials.** Apply this check before the transport-mode gate. When the primary and duplicate have opposite directions, the higher EndpointId retains the duplicate as `peer_selection`. It has no local expiry, even when the primary reports a direct path. Only the lower EndpointId applies the local timer to this pair. Two independent timers could close opposite connections when one peer observed an overlap and the other observed a fresh dial. Local TLS completion order does not resolve that ambiguity.

**Eligibility and grace.** For all other duplicates, including those at the lower EndpointId, the gate for timed NAT candidates is `mode.relay && mode.direct_ip`. A direct primary shortens the window to grace. With a single transport, one superseded connection can accept inbound streams during grace to cover a first message already in transit. That draining connection cannot be promoted.

**Release and promotion.** A timed NAT candidate expires after at most one minute in production, or leaves sooner when a direct primary is observed and the candidate is at least grace age. Neither condition expires `peer_selection`. Both kinds share one slot and can be displaced, retired, closed, released on manual reconnect or removed at shutdown. Either can become primary on `path_selected` or `primary_closed`. For `peer_redial`, release the standby and give only inbound grace to the old primary. The previous pair cannot return. See `primary-follows-transport-selection` for the promotion rules.

**Decide: a candidate keeps its accept loop.** A candidate that cannot accept inbound streams is not a usable path, and the two peers can legitimately race while each decides which connection is preferred. Keeping the accept loop means an inbound message that arrives on the candidate is handled normally instead of stalling until a delivery deadline.

**Observability.** Losing a standby while the primary remains live does not trigger a retry or state transition. The standby event records `hold_kind=hold` or `grace` with `hold_ms` for timed candidates, and `hold_kind=peer_selection` without `hold_ms` for the waiting peer. Separate events distinguish inbound grace, explicit release, promotion and connection closure.

**Test override.** The loopback endpoint always reports direct. A test-only override lets tests exercise the full hold window, displacement, release and shutdown independently of the direct-primary grace period.

## Risks / Trade-offs

- A third-party client may keep both connections open indefinitely. The waiting endpoint then pays for one extra standby until replacement, retirement, closure or shutdown. An independent timeout would reintroduce the race.
- The peers may temporarily use different primaries. Both accept inbound streams on their standby, and neither replays a message when selection changes.
- A timed NAT candidate still expires if no further path refresh arrives.
- **The retention path cannot be verified against a real relay endpoint in the test suite** → covered by the production gate's unit test, by an integration test over the test override, and by the two-peer acceptance run described in `tasks.md`; `PLAN.md` records the coverage gap explicitly.

## Migration Plan

No stored data, wire protocol, or configuration file changes, so there is nothing to migrate. The change is additive at runtime: an existing session simply keeps a connection it previously closed. Reverting the commit restores the previous behaviour without touching state on disk.

## Open Questions

None remaining that affect the specs, the approach, or the tasks. The production hold window is a tuned value rather than an open decision: it is configuration, and the acceptance run can change it without changing any requirement.
