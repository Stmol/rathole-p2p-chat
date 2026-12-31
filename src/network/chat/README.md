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
- The transport creates one `PeerSession` per approved endpoint grant. Several grants can belong to one local contact.
- Incoming traffic is authorised from the authenticated Iroh `EndpointId`; an identity field inside CBOR is not trusted.
- The allowlist maps each endpoint to one `Grant` with a contact ID and a unique instance ID. These values never enter v1 frames.

An incoming handshake captures an immutable permission snapshot before it starts.
After authentication the endpoint must have the same grant in that snapshot
and in the live map. Session actors own their grant for life, including dials,
standby connections and queued exchanges. Reassigning an endpoint or regranting
it to the same contact replaces its actor. Continuous grants keep their actors.
The session map lock precedes the permission write lock during a durable edit.
All replaced actors are detached before releasing the session map. Shutdown
runs outside both locks. A cleanup error cannot restore access.

State queries, manual reconnect and send admission require the expected peer
and grant. Dispatch checks the actor's grant again. Incoming streams reserve
queue capacity before checking the grant and publishing under the permission
read lock. Only publication permits an Accepted reply. During a rebuild the
application closes the old incoming receiver to new reservations, then drains
it until every outstanding queue permit has been used or released. It installs
the new receivers before shutting down the previous transport.
Incoming text, connection updates and delivery handles retain the original
peer and grant. The application preserves accepted text and submission outcomes
and ignores stale connection updates.

`Connected` means that a local Iroh/QUIC connection has completed its handshake. It is not remote presence. Sending is rejected while a contact is `Connecting` or `Not connected`.

### Transport modes

The configured mode is a local policy input, not a report of the path Iroh currently selected. `IrohPathMode::transport_plan` is the single definition of what each mode configures:

| Mode | Relays | Direct IP | Notes |
|---|---|---|---|
| `auto` | yes | yes | Iroh picks the best usable path and falls back to a relay. |
| `relay-only` | yes | no | Direct IP transports are removed, which also makes hole punching impossible. |
| `direct-only` | no | yes | LAN discovery via mDNS, no relay fallback. |

Only direct-only adds the n0 mDNS lookup service. The default pkarr publisher filters out IP addresses, so relay-free clients otherwise lack a bootstrap address for a new ID. The mDNS address filter allows private or link-local IPv4 and link-local IPv6. It excludes public IPs, shared carrier address space, IPv6 ULA and relay URLs. The public endpoint ID, local addresses and port are visible to other multicast listeners. A discovery record is only a routing hint. Authorization still requires the authenticated endpoint ID on the allowlist. Multicast discovery alone does not establish that UDP can pass between clients.

The production endpoint configures the locally enabled relay set as Iroh's custom relay map. A mode that uses relays with no enabled relay is a start error, not a substitution: falling back to Iroh's built-in map would make "disable every relay" a silent no-op that contradicts both the stored configuration and what the TUI displayed. The application refuses the change that would cause it, so the user is told to enable a relay instead.

Both the transport set and relay selection are fixed by Iroh at bind time. Changing either therefore rebuilds the endpoint with the same device secret, which keeps the peer ID and every stored contact valid while dropping live connections.

Admission and `Connected` never wait for a direct path. Outbound dials wait for QUIC [handshake confirmation](https://www.rfc-editor.org/rfc/rfc9001.html#section-4.1.2) within the existing dial budget. Iroh 1.7 exposes the received `HANDSHAKE_DONE` count in connection statistics, which the dial checks every ten milliseconds until confirmation, closure or timeout. This confirms transport progress only. A selected relay route can stop forwarding. The sender sees `Unconfirmed` if an admitted exchange stalls or times out. Use `session_path_stalled` and the adjacent Iroh trace to investigate. Auto can move to direct IP later.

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
- any successful connection clears scheduled backoff and failure history. An existing outbound handshake can finish concurrently and its failure cannot demote a working primary.
- an explicit user reconnect request clears the accumulated backoff and starts or reuses one outbound attempt immediately.
- attempts stop when the session is shut down or the contact is removed.

Delays start at `DialRetryPolicy::initial_backoff`, double per consecutive failure, are capped by `DialRetryPolicy::max_backoff`, and carry jitter so two peers that lost the same connection do not dial in lockstep. Because `Endpoint::bind` returns before Iroh has selected a relay, the first attempt of a session waits (bounded by `DialRetryPolicy::transport_ready_timeout`) for at least one home relay before dialing. The wait is skipped for modes without relays.

Recovery re-establishes the *connection* only. It never re-sends an admitted message whose outcome is unknown: the v1 protocol has no receiver-side deduplication, so a blind resend could duplicate a delivered message.

Revoking grants closes their sessions, cancels outstanding deliveries with `NotAContact`, and stops recovery. A verified contact can be removed even during reconnect.

## Connections and streams

When a contact is reachable, its peer session owns one long-lived Iroh connection. Each message opens a new bidirectional stream and performs exactly one request-response exchange:

```text
Text -> Accepted | Rejected
```

The connection is reused across messages and idle periods. Independent streams may be active in both directions at once. If both peers dial simultaneously, a deterministic local/remote `EndpointId` rule selects the initial primary connection. A stream-level protocol error resets that stream without evicting a healthy connection.

An endpoint-local counter orders inbound handshake starts and attachment to the session. An incoming attempt begun after attachment can indicate a restart. Only after authentication and allowlist admission does it supersede the old pair. The previous primary gets inbound grace and cannot be promoted again. Outbound admission waits for QUIC handshake confirmation. Its completion time cannot tell us when the peer saw the incoming attempt.

Overlapping opposite dials initially prefer the lower endpoint ID's outbound connection. One side may see overlap while the other sees a redial. To avoid closing each other's primary, the higher ID observing overlap retains one alternative as `peer_selection` in every mode. There is no local expiry, even on a direct path. The other peer can close either connection. A third-party peer can leave the extra connection open for the session lifetime. Displacement, redial, manual reconnect, retirement and shutdown still release it.

Iroh 1.7 can apply the selected route to multiple connections for the same peer. Each connection has its own paths, counters and path IDs.

- if the primary has no selected path but the candidate has one, the candidate becomes primary. If both have one the primary stays in place.
- closing the primary while a live candidate exists promotes that candidate. A stream failure observing the same close before the connection monitor takes the same path. A second observation has no effect.
- on each `SESSION_HEALTH_TICK` the actor re-reads route selection and the primary's decoded QUIC frame counters. A new UDP port can leave a working primary without visible selection. A selected path on the primary or standby, or growth in ACK, PATH_ACK, PING or STREAM frames received on the primary, refreshes the loss window. Each new primary starts with its own baseline. Without either signal for longer than `PRIMARY_PATH_LOST_AFTER`, the session reports `Not connected` and schedules a retry. The extra evidence does not supply a route for display or count as a receipt.
- the first counter sample precedes the stream task. Each health tick follows that exchange on the same connection even if the primary changes. Received bytes, idle time before transmission, a missing or changed path ID, or a counter reset restart the observation window. Ten seconds with outgoing bytes and zero incoming bytes trigger `PathStalled`. A failure on the old connection leaves the replacement primary intact. Lost packets alone do not trigger recovery. Unrelated inbound traffic can mask an asymmetric failure until the delivery deadline.
- a message whose delivery outcome is unknown — `TimedOut`, `Transport(_)`, or `PathStalled` — retires the connection it used, so the next queued message opens a stream on a fresh connection. A deterministic failure (`Rejected`, `ProtocolViolation`, validation, queue overflow, shutdown, or a not-connected peer) never retires one, because that would turn a protocol answer into a re-dial loop;
- a message that was admitted but has not started its exchange stays queued while a reconnect is in flight or scheduled, and is delivered on the connection that attaches next; its own delivery deadline still bounds the wait;
- an explicit user reconnect retires a live primary and dials immediately, so it is a deterministic manual exit rather than a no-op while a stale connection is still open.

All of this is runtime-only: it never creates a second logical session, never re-sends a message, and preserves the `Connected` state and the session duration across a promotion.

Relay connectivity is diagnostic only. One watcher per transport consumes each observed home-relay snapshot once and logs `relay_health_changed` on transitions. A watch channel carries the current disconnected flag and cumulative outage count. Each attached connection takes its own baseline. An exchange keeps that baseline across promotions so `session_path_stalled` can report a brief observed outage even after the relay recovers. Iroh can coalesce changes before the watcher observes them.

Contact initialization leaves an existing inbound session alone. Before dispatch or timed standby release, the actor handles an already confirmed primary close, even if the close notification is still queued. Closing an old draining connection cannot postpone a retry. Observed selection changes reset the exchange's stall window even when the path returns to the original route before the next tick.

When the local endpoint controls release, Auto retains one candidate for Iroh NAT traversal. The hold lasts up to `STANDBY_CONNECTION_HOLD` while the primary is indirect and at least `CANDIDATE_GRACE` before an early release for a direct primary. A newer candidate displaces the older one.

When the local endpoint controls release in relay-only or direct-only, the losing connection gets inbound grace only. At most one such connection accepts inbound streams for `CANDIDATE_GRACE` because the other client can already be sending its first text. Expiry or displacement stops new admissions. Active exchanges can finish within their own deadlines. In all modes only the primary opens new outbound streams.

The transport uses the authenticated connection for peer identity and the stream for one complete, already-delimited protocol document. It does not add identity, presence, ordering, or persistence fields to the CBOR envelope.

## Framing and bounds

Each stream document is preceded by a four-byte big-endian length prefix. The declared CBOR document and the encoded protocol document are capped at 32 KiB. A stream containing trailing bytes after its one document is rejected.

Current runtime bounds are deliberately finite:

- per-peer incoming and outgoing message queues: 64 messages;
- inbound peer sessions: 64;
- inbound stream handlers: 64;
- concurrent outbound dials: 8;
- inbound stream operation timeout: 5 seconds;
- per-attempt contact dial timeout: 10 seconds in production for a transport plan without relays, and 30 seconds for a plan that may use one, because a relay handshake must first establish the relay connection that carries it;
- relay-readiness wait before a session's first attempt: 10 seconds in production;
- recovery backoff: 1 second initial, 30 seconds maximum, with 80–120 % jitter;
- delay before re-dialing after a lost connection, after a stalled path, or after a delivery whose outcome is unknown: 500 milliseconds in production;
- one standby per peer, either waiting for peer selection or a timed NAT candidate;
- timed NAT hold while the primary is indirect: 60 seconds in production;
- inbound grace and minimum age for early release of a timed NAT candidate: 10 seconds in production;
- session re-evaluation of selected paths: every 2 seconds in production;
- absence of both selection and primary receive progress before recovery: 15 seconds in production;
- no acknowledged progress on the selected path during a delivery before it is treated as stalled: 10 seconds in production, and only when bytes were sent while none were received;
- local delivery deadline: 30 seconds in production, including queueing and stream I/O.

Tests use shorter dial, recovery, and delivery budgets where necessary to keep negative-path tests bounded; those test budgets are not user-facing runtime behavior.

A full per-peer outgoing queue returns `QueueFull` immediately instead of blocking the caller. Outgoing messages are attempted FIFO per peer, which is the order in which streams are opened and not a promise about the order in which they complete.

## Delivery semantics

`send_text` admits only a valid message addressed to a local contact whose session is connected. A successful `DeliveryHandle` completes after the remote Rathole runtime returns `Accepted`. The bridge preserves explicit rejection and reports an interrupted exchange or invalid receipt as `Unconfirmed`. A message can arrive after the sender has already stopped waiting. The underlying error determines whether the connection should be retired.

The transport is online-only. It does not persist messages, retry unknown delivery outcomes, deduplicate messages, assign sequence numbers, provide an offline mailbox, or claim that a message was read.

For cross-machine troubleshooting, `message_id` and `stream_id` can be correlated between logs. `connection_id` is local to one process and must not be treated as a globally shared identifier. See [`docs/diagnostics.md`](../../../docs/diagnostics.md).
