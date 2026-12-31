# Spec Delta

## ADDED Requirements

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
