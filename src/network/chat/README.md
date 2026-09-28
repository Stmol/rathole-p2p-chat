# Rathole Iroh Chat Transport

This module adapts the standalone Rathole wire protocol to authenticated Iroh connections. It owns peer sessions, connection lifecycle, stream framing, delivery admission, and runtime connection state. It does not own the CBOR schema; that contract is documented in [`src/protocol/README.md`](../../protocol/README.md).

## Internal architecture

`SessionActor` owns the lifecycle of each peer: queueing, delivery completion,
connection selection, primary/draining transitions, path diagnostics, and
shutdown. The delivery policy owns one complete message exchange, including
framing, receipt validation, authorization ordering, deadlines, cancellation,
and stream-reset decisions. The Iroh adapter owns only opened-stream primitives,
including Iroh send completion and best-effort reset/stop operations. This
separation keeps a failed or malformed stream local to that stream rather than
turning it into a peer-session connection failure.

## Transport boundary

- The chat endpoint uses the versioned ALPN `rathole/chat/1`.
- One `ChatTransport` is started for a TUI session and is closed when that session exits.
- The transport creates one `PeerSession` per locally stored contact.
- Incoming traffic is authorised from the authenticated Iroh `EndpointId`; an identity field inside CBOR is not trusted.
- A contact may receive traffic only while it is in the local contact allowlist.

`Connected` means that a local Iroh/QUIC connection has completed its handshake. It is not remote presence. Sending is rejected while a contact is `Connecting` or `Not connected`.

### Transport modes

The configured mode is a local policy input, not a report of the path Iroh currently selected. `IrohPathMode::transport_plan` is the single definition of what each mode configures:

| Mode | Relays | Direct IP | Notes |
|---|---|---|---|
| `auto` | yes | yes | Iroh picks the best usable path and falls back to a relay. |
| `relay-only` | yes | no | Direct IP transports are removed, which also makes hole punching impossible. |
| `direct-only` | no | yes | Relays are disabled, so the endpoint cannot traverse a restrictive NAT. |

The production endpoint configures the locally enabled relay set as Iroh's custom relay map. A mode that uses relays with no enabled relay is a start error, not a substitution: falling back to Iroh's built-in map would make "disable every relay" a silent no-op that contradicts both the stored configuration and what the TUI displayed. The application refuses the change that would cause it, so the user is told to enable a relay instead.

Both the transport set and relay selection are fixed by Iroh at bind time. Changing either therefore rebuilds the endpoint with the same device secret, which keeps the peer ID and every stored contact valid while dropping live connections.

A relay-backed connection is ready for message delivery once the handshake completes, in the sense that admission and `Connected` never wait for a direct path. That is a statement about readiness, not about throughput. A selected relay path is not evidence that the relay is currently forwarding data: a public relay can throttle a connection, the endpoint's relay client can be reconnecting, and a peer pair that cannot hole-punch stays on the relay for the whole session. Because the delivery deadline is finite and a message whose outcome is unknown is never re-sent, an impaired relay path surfaces as `timed out` rather than as a silent delay. The Iroh trace file beside the JSONL log is what distinguishes those cases. Direct IP is an opportunistic optimization that Iroh may select later in `auto` mode. Selected-path diagnostics describe the transport path Iroh currently prefers; they do not gate message admission or delivery readiness.

## Peer-session lifecycle and recovery

The external state is:

```text
Not connected <-> Connecting --(handshake ok)--> Connected
       ^                                              |
       +-----------------(connection lost)------------+
```

While the contact exists in the local allowlist and the application is running, the session is responsible for re-establishing itself:

- a failed dial schedules the next attempt and keeps the session retrying;
- losing an established connection schedules a shorter reconnect attempt;
- any successful connection, including an inbound one, cancels the pending attempt and clears the failure history;
- an explicit user reconnect request clears the accumulated backoff and attempts immediately;
- attempts stop when the session is shut down or the contact is removed.

Delays start at `DialRetryPolicy::initial_backoff`, double per consecutive failure, are capped by `DialRetryPolicy::max_backoff`, and carry jitter so two peers that lost the same connection do not dial in lockstep. Because `Endpoint::bind` returns before Iroh has selected a relay, the first attempt of a session waits (bounded by `DialRetryPolicy::transport_ready_timeout`) for at least one home relay before dialing. The wait is skipped for modes without relays.

Recovery re-establishes the *connection* only. It never re-sends an admitted message whose outcome is unknown: the v1 protocol has no receiver-side deduplication, so a blind resend could duplicate a delivered message.

Removing a contact closes its peer session, cancels active and queued deliveries with `NotAContact`, and stops its recovery schedule. Removal is blocked while the contact is still `Connecting`.

## Connections and streams

When a contact is reachable, its peer session owns one long-lived Iroh connection. Each message opens a new bidirectional stream and performs exactly one request-response exchange:

```text
Text -> Accepted | Rejected
```

The connection is reused across messages and idle periods. Independent streams may be active in both directions at once. If both peers dial simultaneously, a deterministic local/remote `EndpointId` rule keeps one preferred connection. A stream-level protocol error resets that stream without evicting a healthy connection.

The connection that loses that decision is not closed immediately. Iroh begins QUIC NAT traversal only from the client side of a connection, so a peer that dropped its own dial would own no client-side connection to the peer and could never attempt a direct path at all. While the mode configures both relays and direct IP, and while the preferred connection is not already direct, the losing connection is retained as a *candidate* for a bounded window (`STANDBY_CONNECTION_HOLD`, one minute in production, matching Iroh's own path-upgrade interval). A candidate carries no message streams; it keeps its inbound accept loop so it remains a usable path. It is released on the first of: the preferred path becoming direct, the hold window expiring, displacement by a newer candidate, the connection closing, or the session shutting down. At most `MAX_STANDBY_CONNECTIONS_PER_PEER` candidate is retained per contact.

The transport uses the authenticated connection for peer identity and the stream for one complete, already-delimited protocol document. It does not add identity, presence, ordering, or persistence fields to the CBOR envelope.

## Framing and bounds

Each stream document is preceded by a four-byte big-endian length prefix. The declared CBOR document and the encoded protocol document are capped at 32 KiB. A stream containing trailing bytes after its one document is rejected.

Current runtime bounds are deliberately finite:

- per-peer incoming and outgoing message queues: 64 messages;
- inbound peer sessions: 64;
- inbound stream handlers: 64;
- concurrent outbound dials: 8;
- inbound stream operation timeout: 5 seconds;
- per-attempt contact dial timeout: 10 seconds in production;
- relay-readiness wait before a session's first attempt: 10 seconds in production;
- recovery backoff: 1 second initial, 30 seconds maximum, with 80–120 % jitter;
- delay before re-dialing after a lost connection: 500 milliseconds in production;
- local delivery deadline: 30 seconds in production, including queueing and stream I/O.

Tests use shorter dial, recovery, and delivery budgets where necessary to keep negative-path tests bounded; those test budgets are not user-facing runtime behavior.

A full per-peer outgoing queue returns `QueueFull` immediately instead of blocking the caller. Outgoing messages are attempted FIFO per peer, which is the order in which streams are opened and not a promise about the order in which they complete.

## Delivery semantics

`send_text` admits only a valid message addressed to a local contact whose session is connected. A successful `DeliveryHandle` completes after the remote Rathole runtime returns `Accepted`. `Rejected`, queue overflow, cancellation, timeout, protocol failure, transport failure, and shutdown remain distinct error outcomes.

The transport is online-only. It does not persist messages, retry unknown delivery outcomes, deduplicate messages, assign sequence numbers, provide an offline mailbox, or claim that a message was read.

For cross-machine troubleshooting, `message_id` and `stream_id` can be correlated between logs. `connection_id` is local to one process and must not be treated as a globally shared identifier. See [`docs/diagnostics.md`](../../../docs/diagnostics.md).
