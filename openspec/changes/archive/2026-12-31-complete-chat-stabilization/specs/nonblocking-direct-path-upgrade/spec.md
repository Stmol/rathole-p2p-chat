## ADDED Requirements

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
