# nonblocking-direct-path-upgrade Specification

## Purpose

Keep a relay-backed chat immediately usable while the transport quietly attempts a faster direct path and safely falls back to the relay whenever that attempt does not succeed.

## Requirements

### Requirement: A relay-backed session is ready for messages

Once a contact session is `Connected` and its selected working path is a relay, the session SHALL be eligible for normal message delivery. Message delivery SHALL NOT wait for a direct path to be discovered, validated, or selected.

#### Scenario: First message while direct-path discovery is unfinished

- **WHEN** a contact is `Connected` through a relay and a direct path attempt is still in progress
- **THEN** sending a message starts the normal message exchange over the currently working path without waiting for the direct attempt
- **AND** the message is not kept pending solely because the direct path is not ready

#### Scenario: New message during a direct-path attempt

- **WHEN** a contact remains `Connected` through a relay while the transport probes a direct path
- **THEN** a newly admitted message can use the relay and follows the existing delivery and receipt rules

### Requirement: Direct-path improvement is non-blocking

The transport SHALL attempt to establish a direct path independently of ordinary message exchange. A direct-path attempt SHALL NOT pause, cancel, replace, or delay a working relay path before the direct path is usable.

#### Scenario: Relay continues during direct-path probing

- **WHEN** the transport is probing a possible direct path for a relay-backed session
- **THEN** the relay remains available for new and in-flight message streams
- **AND** the contact remains `Connected` unless the working connection itself is lost

#### Scenario: Direct path becomes usable

- **WHEN** a direct path is successfully established and selected by the transport
- **THEN** subsequent traffic may use the direct path
- **AND** the logical contact session remains the same connected session
- **AND** path diagnostics report the newly selected path without presenting a reconnect or delivery failure

### Requirement: Relay remains the safe fallback

If a direct path attempt fails, times out, is rejected by the network, or becomes unusable later, the transport SHALL keep the relay path as the working fallback whenever the relay connection is still available. A failed direct-path attempt SHALL NOT by itself change the contact to `Not connected` or fail a message.

#### Scenario: Direct-path attempt cannot be established

- **WHEN** the relay-backed session is connected but the direct-path attempt fails or times out
- **THEN** the contact remains `Connected` through the relay
- **AND** messages continue to use the relay under the existing delivery deadline and error semantics
- **AND** the user is not shown a direct-path error as a message-delivery failure

#### Scenario: Direct path is later lost

- **WHEN** the selected direct path stops working while the relay remains available
- **THEN** traffic returns to the relay without requiring a new logical contact connection
- **AND** the contact remains `Connected`

### Requirement: Path changes do not duplicate or silently discard messages

Path discovery, validation, and selection changes SHALL preserve the existing per-message delivery contract. A path change SHALL NOT create an additional user-visible send, silently discard an admitted message, or make a message wait for direct-path readiness.

#### Scenario: Message is in flight during path migration

- **WHEN** a message stream is in flight and the selected path changes between relay and direct or back to relay
- **THEN** the existing stream continues according to the normal delivery and receipt rules
- **AND** the sender reports one final delivery outcome for that message

#### Scenario: Path migration does not alter message identity

- **WHEN** a message is sent while the session changes paths
- **THEN** the message keeps its original message identity and timestamp
- **AND** no retry or reconnect is introduced solely to wait for a direct path

### Requirement: Path-upgrade state remains transparent to users

The user-facing contact state SHALL describe logical connectivity, not an intermediate direct-path attempt. The selected-path diagnostic MAY change as the transport changes paths, but the application SHALL NOT expose a separate waiting state for direct-path discovery.

#### Scenario: Direct-path probing is visible only through existing diagnostics

- **WHEN** a connected session moves from relay to direct or remains on relay after a failed attempt
- **THEN** the contact remains shown as `Connected`
- **AND** the existing selected-path diagnostics may show the current relay or direct path
- **AND** the wire protocol, contact storage, and relay configuration remain unchanged

### Requirement: A non-preferred connection remains available as a direct-path candidate

Only the primary SHALL open new outgoing streams. A standby SHALL accept inbound streams and allow existing exchanges to finish. For opposite dials only the lower EndpointId SHALL time duplicate release. The higher EndpointId SHALL retain one opposite-direction standby pending peer selection regardless of mode. Outside this waiting rule, only Auto SHALL temporarily retain a promotable NAT candidate.

#### Scenario: Both peers dial at the same time

- **WHEN** two peers establish connections to each other in both directions, and the mode configures both relays and direct IP, and the preferred connection is not already direct
- **THEN** the lower EndpointId retains a timed NAT candidate
- **AND** the higher EndpointId waits for peer selection without a local deadline
- **AND** each peer opens new outgoing streams only on its own primary

#### Scenario: The preferred path is already direct

- **WHEN** a timed NAT candidate is retained with a direct primary
- **THEN** the primary's path only permits release after the candidate reaches grace age

#### Scenario: Only one transport is configured

- **WHEN** opposite dials overlap in Relay only or Direct only
- **THEN** the lower EndpointId gives the superseded connection bounded inbound grace without promotion
- **AND** the higher EndpointId retains the opposite-direction standby for peer selection

### Requirement: Timed and peer-selected alternatives share one standby slot

Retention SHALL be bounded to one standby per contact. A local deadline and direct-path release SHALL apply only to timed NAT candidates. Both kinds SHALL be eligible for promotion on path selection or natural primary closure. Displacement, retirement, manual reconnect, closure and shutdown SHALL remove the affected standby.

#### Scenario: The peer leaves both connections open

- **WHEN** the higher EndpointId waits for peer selection and the primary remains direct beyond the configured hold
- **THEN** no local timer or direct-path observation releases the opposite-direction standby
- **AND** the standby remains available for promotion

#### Scenario: A fresh inbound redial replaces a pair

- **WHEN** the session promotes a fresh authenticated peer redial
- **THEN** it releases the old standby and gives the old primary only inbound grace
- **AND** neither old connection can be promoted again

#### Scenario: The preferred path becomes direct

- **WHEN** the primary has a direct path and a timed NAT candidate has reached grace age
- **THEN** the candidate is released and the session remains `Connected`
- **AND** no message outcome, message identity, or connected duration is affected

#### Scenario: The hold window elapses

- **WHEN** a timed NAT candidate expires while the preferred path is still not direct
- **THEN** the candidate is released and the session remains `Connected` on its preferred path

#### Scenario: The retained connection is lost

- **WHEN** a retained candidate closes on its own or is closed by the peer
- **THEN** it leaves the standby set without changing the contact's connection state and without scheduling a dial retry

#### Scenario: More candidates than the limit

- **WHEN** a session would retain more candidates than the configured limit for one contact
- **THEN** the oldest candidate is released and the newest is retained

### Requirement: Retention is observable and does not disturb the session

The transport SHALL record standby retention and explicit release. Retention SHALL NOT create a second logical session, change the reported connection state, duplicate or discard a message, or alter the selected-path diagnostics of the primary.

#### Scenario: Retention is recorded

- **WHEN** a session retains a candidate
- **THEN** the event names the connection, its direction and its retention kind
- **AND** timed holds record `hold_ms` while `peer_selection` omits it

#### Scenario: Release is recorded with its cause

- **WHEN** the session explicitly releases a standby
- **THEN** the event names the connection and the reason for release

#### Scenario: Messages are unaffected

- **WHEN** a message is admitted while a candidate is retained
- **THEN** it is exchanged on the preferred connection under the existing delivery and receipt rules
- **AND** exactly one final delivery outcome is reported for it

#### Scenario: Diagnostics still describe the preferred path

- **WHEN** the contact details view is rendered while a candidate is retained
- **THEN** the reported selected path is the preferred connection's path, and no candidate path is presented

### Requirement: The session follows the transport's selected connection

The session SHALL prefer a connection with a selected path. Promoting an established connection SHALL preserve the externally visible connection state and logical session duration.

#### Scenario: The transport selects a retained candidate

- **WHEN** the primary connection owns no selected path and a retained candidate owns one
- **THEN** the candidate becomes the primary connection
- **AND** the contact remains `Connected` with its existing session duration
- **AND** the promotion is recorded with the connection identifiers and the reason
- **AND** no message is re-sent or duplicated

#### Scenario: Several connections share the selected route

- **WHEN** a primary and a standby both report a selected path
- **THEN** path observations alone do not change the primary

#### Scenario: A peer reconnects while a previous connection still appears live

- **WHEN** a new inbound handshake starts after the primary attached and succeeds for the same authorized peer
- **THEN** the new connection becomes primary without publishing a disconnect
- **AND** the previous connections cannot be promoted again
- **AND** an in-flight message stays on its original connection without retransmission by the application

#### Scenario: A delayed outgoing handshake overlaps an inbound connection

- **WHEN** the higher EndpointId completes an outbound dial after attaching its preferred inbound connection
- **THEN** the order of local TLS completion alone does not promote the outbound connection
- **AND** the higher EndpointId keeps that alternative available beyond local grace
- **AND** if the peer closes the alternative, the inbound primary continues carrying messages without another dial

#### Scenario: The other peer observed a fresh redial

- **WHEN** the lower EndpointId accepts the higher peer's fresh redial and closes the old connection after inbound grace
- **THEN** the higher EndpointId promotes its live alternative without disconnecting or dialing again
- **AND** only the new primary opens subsequent outgoing streams

### Requirement: A lost primary is replaced by a live candidate

When the primary closes naturally, the session SHALL promote a live standby, including one awaiting peer selection, without publishing a disconnect. If none is usable it SHALL report the loss and schedule recovery. Connections draining under inbound grace SHALL NOT be promoted.

#### Scenario: The primary closes while a candidate is live

- **WHEN** the primary connection closes and a retained candidate has not closed
- **THEN** the candidate becomes the primary connection
- **AND** the contact remains `Connected`
- **AND** a message can be delivered over the promoted connection

#### Scenario: An active stream observes primary closure before the monitor

- **WHEN** an exchange fails without a receipt and the transport already reports the primary closed
- **THEN** a live standby is promoted even if the close notification has not reached the session
- **AND** the interrupted message settles once without replay
- **AND** a subsequent message can use the surviving connection without another dial

#### Scenario: The primary closes with no candidate

- **WHEN** the primary connection closes and no other connection of the session is usable
- **THEN** the contact becomes `Not connected` and the ordinary retry schedule applies

### Requirement: Path loss requires sustained absence of both selection and decoded progress

The session SHALL periodically check for a selected path on the primary or standby and for increases in decoded incoming ACK, PATH_ACK, STREAM or PING frame counts on the current primary. Either observation SHALL refresh the loss window. Each primary assignment SHALL start a fresh window with that connection's own counter baseline. The session SHALL record `session_path_lost` only when more than the configured window (15 seconds in production) has elapsed without either observation.

#### Scenario: The selected path is lost without a close

- **WHEN** a health check finds a connected session past the window without either selection or decoded progress
- **THEN** the session records the loss, cancels any active exchange on that primary through the transport-error path and reports `Not connected`
- **AND** the ordinary retry schedule starts
- **AND** the session does not wait for the transport to close the connection

#### Scenario: A new primary has time to be selected

- **WHEN** a connection attaches as primary or is promoted from standby
- **THEN** the session grants it a full window and compares subsequent counts only with samples from this assignment
- **AND** frames decoded before promotion do not count as new progress

#### Scenario: Some connection still owns the selection

- **WHEN** any primary or candidate connection owns a selected path
- **THEN** the session refreshes the loss window even during idle chat

#### Scenario: An unselected primary continues receiving traffic

- **WHEN** neither connection reports a selected path but the current primary receives new decoded ACK, PATH_ACK, STREAM or PING frames within each window
- **THEN** the session does not declare path loss, including when only keepalive acknowledgements arrive
- **AND** the session reports no invented path or remote address
- **AND** an outstanding delivery still needs its matching application receipt and keeps its original deadline

#### Scenario: Traffic does not demonstrate current primary progress

- **WHEN** no path is selected and only raw UDP bytes, local sends or decoded frames on other connections increase
- **THEN** those observations do not refresh the window
- **AND** an unchanged nonzero primary counter does not refresh it either

### Requirement: Timed retention follows the primary's reported path

For timed NAT candidates in Auto, the window SHALL be the full hold while the primary does not report a direct path and a shorter grace while it reports a direct path. A direct path alone SHALL NOT release a connection younger than grace. For opposite dials only the lower EndpointId SHALL apply a duplicate expiry timer. The higher EndpointId SHALL keep one promotable alternative pending peer selection in all modes.

#### Scenario: The primary reports a direct path

- **WHEN** a timed NAT candidate is retained while the primary reports a direct path
- **THEN** it is retained for the grace window
- **AND** it is not released as redundant before that window has elapsed

#### Scenario: The primary does not report a direct path

- **WHEN** a timed NAT candidate is retained while the primary reports a relay path, a custom path, or no path
- **THEN** it is retained for the full hold window

#### Scenario: A single transport is enabled

- **WHEN** a duplicate in Direct only or Relay only is outside the peer-selection rule
- **THEN** it receives only bounded inbound grace and cannot be promoted
- **AND** at most one draining connection accepts new inbound streams at a time

### Requirement: An explicit reconnect retires a live primary

A user-requested reconnect SHALL retire any current primary, release standby and clear accumulated backoff. The session SHALL start a dial immediately unless one is already running.

#### Scenario: Reconnect while connected

- **WHEN** the user requests a reconnect for a connected contact
- **THEN** the current primary drains without opening new outgoing streams
- **AND** one dial proceeds without waiting for the backoff
- **AND** the contact returns to `Connected` once a connection is established

### Requirement: A dial budget fits the transport the attempt uses

The per-attempt outbound dial budget SHALL be longer for a transport plan that may use a relay than for one that cannot, because a relay dial must first establish the relay connection that carries the handshake. The budget SHALL exist to abandon an unreachable peer and SHALL NOT be short enough to abort a handshake that is completing.

#### Scenario: A mode that may use a relay

- **WHEN** a session starts an outbound attempt and the configured mode may use a relay
- **THEN** the attempt receives the longer relay dial budget

#### Scenario: A mode without relays

- **WHEN** a session starts an outbound attempt and the configured mode configures no relays
- **THEN** the attempt receives the shorter direct dial budget

#### Scenario: An attempt exceeds its budget

- **WHEN** an attempt exceeds its budget
- **THEN** the session records the timeout, schedules the ordinary retry, and does not treat the timeout as evidence that the peer is absent

### Requirement: A path that carries nothing is detected during a delivery

While a delivery is in flight on a connection whose selected path sent bytes and received none for the configured stall window, the session SHALL fail the delivery with a distinct stalled-path outcome and retire that connection. If it is still primary the session SHALL report `Not connected` and start recovery. A path that carries acknowledgements SHALL NOT be declared stalled, and packet-loss growth SHALL NOT by itself decide the verdict.

#### Scenario: The selected path carries no acknowledged progress

- **WHEN** a delivery on the current primary has been in flight for the stall window while its selected path sent bytes and received none
- **THEN** the delivery fails as stalled
- **AND** the connection is retired
- **AND** the contact becomes `Not connected`
- **AND** the immediate reconnect attempt starts
- **AND** the measured counters are recorded with the verdict

#### Scenario: A delivery stays on the previous connection

- **WHEN** a replacement primary attaches while a delivery is in flight and the original connection stalls
- **THEN** the original exchange fails without being sent again
- **AND** the new primary remains connected

#### Scenario: Counter observations belong to different paths

- **WHEN** a path changes, disappears or its counters reset
- **THEN** the observation window restarts without attributing earlier traffic to the new path

#### Scenario: A slow path that still carries acknowledgements

- **WHEN** a delivery is slow but its selected path received at least one byte during the window
- **THEN** the session does not declare the path stalled and the delivery continues towards its deadline

#### Scenario: Nothing was sent on the path

- **WHEN** no byte was sent on the selected path during the window
- **THEN** the session does not attribute a stall to it

#### Scenario: The path stops being selected

- **WHEN** the connection owns no selected path while a delivery is in flight
- **THEN** the stall detector makes no verdict from a missing path snapshot
- **AND** the session checks the separate loss window using selection on the primary or standby and decoded progress on the current primary
- **AND** transport progress does not extend the delivery deadline or substitute for an application receipt

### Requirement: A connection with an unknown delivery outcome is not reused

When a delivery ends with a failure whose outcome is unknown, the session SHALL retire the connection that delivery used, so the next message is not written into a connection whose state is unknown. A deterministic failure SHALL NOT retire a connection.

#### Scenario: An unknown outcome retires the connection

- **WHEN** a delivery fails with a timeout, a transport failure, or a stalled path on a live connection
- **THEN** that connection is retired and closed
- **AND** the session records the retirement with its reason
- **AND** the next message uses a different connection
- **AND** the failed message is never re-sent

#### Scenario: A deterministic failure leaves the connection alone

- **WHEN** a delivery fails because the peer rejected it, because the peer violated the protocol, because the body was invalid, because the queue was full, because the session is shutting down, or because no connection existed
- **THEN** the connection is not retired

### Requirement: An admitted message survives a reconnect

A message admitted while connected SHALL remain queued if the session loses its primary before opening the stream and recovery is pending. Its original delivery deadline SHALL still bound the wait. New submissions SHALL require a connected session.

#### Scenario: The primary disappears after admission

- **WHEN** an admitted message is waiting and the session has no primary connection but a dial is in flight or scheduled
- **THEN** the message stays queued
- **AND** it is delivered on the next connection that attaches, within its delivery deadline

#### Scenario: No recovery is pending

- **WHEN** a message is admitted, the session has no primary connection, and no dial is in flight or scheduled
- **THEN** the message fails as not connected

#### Scenario: The wait exceeds the delivery deadline

- **WHEN** a queued message reaches its delivery deadline before a connection attaches
- **THEN** it fails as timed out

### Requirement: Relay health is observed and does not drive recovery

The transport SHALL observe the endpoint's home-relay connection status, fold it into an app-owned value, and record one diagnostic event per transition. A relay transition SHALL NOT by itself retire a connection or start an attempt.

#### Scenario: The home relay becomes unavailable

- **WHEN** a configured home relay stops being connected
- **THEN** the transport records the transition with the state and any reported error
- **AND** no connection is retired and no attempt is started because of it
- **AND** a session that later detects a stalled path reports whether the relay was unhealthy during that connection

#### Scenario: The mode configures no relays

- **WHEN** the transport has no relay transports
- **THEN** relay health is reported as not applicable and is never reported as unhealthy

#### Scenario: A relay-capable endpoint has not selected a home relay yet

- **WHEN** the mode may use a relay and the transport reports no home relay status yet
- **THEN** the transport publishes no health value and keeps observing, rather than reporting that relays are unavailable

### Requirement: Direct-only discovery stays local

Direct-only mode SHALL disable relays and disclose that it advertises the public peer ID, local addresses and UDP port via multicast. Only authenticated contacts may exchange chat messages. Auto and relay-only SHALL NOT enable this local announcement.

#### Scenario: Discovery on a multicast LAN

- **WHEN** two authorized peers select direct-only mode and multicast and direct UDP work
- **THEN** they can exchange texts without configuring a relay or manually entering an IP address

#### Scenario: Direct UDP fails

- **WHEN** discovery succeeds but the handshake fails
- **THEN** the session retries within the configured policy without silently enabling a relay

### Requirement: Closure is reconciled before dispatch and timed release

A known closed primary SHALL NOT consume an unstarted message or cause a live alternative to expire before promotion. Closing a superseded connection SHALL NOT reschedule an existing retry. A change of observed path SHALL restart the stall observation for the affected exchange.

#### Scenario: A close races a queued message

- **WHEN** a queued message is ready and the transport already reports its primary closed
- **THEN** a live standby or a new connection can serve the message within its original deadline
- **AND** an exchange that already started is never replayed

#### Scenario: An inbound dial wins the race with contact initialization

- **WHEN** an authorized connection attaches before automatic outbound initialization
- **THEN** initialization preserves the connected session without forcing a manual reconnect

#### Scenario: A close races the standby timer

- **WHEN** a primary is already closed when the standby release deadline fires
- **THEN** the live standby is promoted and the session stays connected

#### Scenario: A route changes and returns

- **WHEN** the delivery observes another selected path and then returns to its former route before the next health tick
- **THEN** time before the change is excluded from the new stall window

### Requirement: Relay observations survive delayed processing

An observed relay outage during a connection SHALL be reflected in its stall diagnostics even if the relay recovered before the session processed the update. Relay health alone SHALL NOT initiate recovery.

#### Scenario: A brief outage ends before the next health tick

- **WHEN** the relay watcher observes disconnection and recovery during the affected connection
- **THEN** a later stall on that connection includes evidence of the outage without attributing it to a new connection
