# Spec Delta

## ADDED Requirements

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
