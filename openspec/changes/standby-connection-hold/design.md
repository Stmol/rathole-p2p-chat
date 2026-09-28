# Design

## Context

See `proposal.md` — Why. Two facts about the current implementation decide the shape of this change:

- The session actor (`src/network/chat/session.rs`) already distinguishes the selected primary connection from connections it no longer uses, and already has a `draining` path that stops the accept loop and closes a connection once its active streams finish. It also has a select loop with a scheduled-deadline branch for dial recovery.
- Iroh runs QUIC NAT traversal per remote endpoint, on the client-side connection with the lowest connection id, and opens a successfully punched path on every other connection to the same remote. Nothing in the application selects or observes that round; the application only decides whether a client-side connection still exists.

## Goals / Non-Goals

**Goals**

- Both peers of a session can run a NAT-traversal attempt for as long as their session is not already direct.
- The retention is bounded in time and in count, and observable in the JSONL diagnostics.
- The connection that carries messages, the reported state, and every delivery rule stay exactly as they are.

**Non-Goals**

- Choosing or steering a transport path. Path selection remains Iroh's.
- Making the relay path faster or more reliable. The trace file added alongside this change is how that class of problem is investigated.
- Retaining connections in modes where the transport cannot punch (`relay-only`, `direct-only`).
- Persisting anything: a candidate is runtime state and is never stored.

## Decisions

**Decide: retain the loser, rather than dial a second connection on demand.** The alternative — keeping one connection and simply dialing the peer again when the session needs a client-side connection — creates new traffic on a schedule, needs its own backoff and its own duplicate-resolution rules, and dials into a NAT that may already be unwilling. The connection is already there, authenticated, and accepted; keeping it for a bounded window costs only its socket.

**Decide: gate retention on "a direct path is still possible", not on the raw number of connections.** The gate is `mode.relay && mode.direct_ip && preferred_path != direct`. A mode without IP transports cannot punch at all, a mode without relays has no slower path to improve on, and a session that is already direct has nothing to gain. Every other case drains immediately, exactly as before.

**Decide: release on any of four triggers, whichever comes first.** The preferred path becoming direct, the hold window elapsing, displacement by a newer candidate, or the connection/session ending. The hold window is one minute in production, matching Iroh's own path-upgrade interval: Iroh re-attempts an upgrade on that cadence anyway, so a longer window costs a second connection without buying another attempt.

**Decide: a candidate keeps its accept loop.** A candidate that cannot accept inbound streams is not a usable path, and the two peers can legitimately race while each decides which connection is preferred. Keeping the accept loop means an inbound message that arrives on the candidate is handled normally instead of stalling until a delivery deadline.

**Decide: release only from the primary's path refresh and the retention timer.** A candidate is not a session event: losing one changes nothing externally, so it must not publish a state transition or schedule a retry. The release path therefore reports through the JSONL log only.

**Decide: make the retention decision overridable in tests.** The test endpoint binds loopback with relays disabled, so its selected path is always direct and the production gate can never retain anything. The override lets the retention state machine — hold, deadline, displacement, release, shutdown — be exercised; without it that code would have no automated coverage at all. The override lives beside the existing test-only transport seams and is compiled out of production builds.

## Risks / Trade-offs

- **Two live connections per contact for up to a minute** → bounded by the mode gate, by the direct-path release, and by `MAX_STANDBY_CONNECTIONS_PER_PEER`. It is one connection, not one per message.
- **An inbound stream arriving on the candidate while the preferred connection is also live** → the accept loop stays on, so such a stream is handled normally. The peers agree on the preferred connection, so this is a race at replacement time, not a steady state; a message is never sent twice by the sender.
- **The release depends on a path refresh, which may already have happened before the candidate was created** → the hold window guarantees release regardless.
- **The retention path cannot be verified against a real relay endpoint in the test suite** → covered by the production gate's unit test, by an integration test over the test override, and by the two-peer acceptance run described in `tasks.md`; `PLAN.md` records the coverage gap explicitly.

## Migration Plan

No stored data, wire protocol, or configuration file changes, so there is nothing to migrate. The change is additive at runtime: an existing session simply keeps a connection it previously closed. Reverting the commit restores the previous behaviour without touching state on disk.

## Open Questions

None remaining that affect the specs, the approach, or the tasks. The production hold window is a tuned value rather than an open decision: it is configuration, and the acceptance run can change it without changing any requirement.
