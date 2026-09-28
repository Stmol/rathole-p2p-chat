# Spec Delta

## ADDED Requirements

### Requirement: A non-preferred connection remains available as a direct-path candidate

While a direct path is still possible, the transport SHALL retain the connection that lost the deterministic primary selection instead of closing it, so that both peers can run the transport's NAT-traversal attempt. The retained connection SHALL NOT carry message streams, and the session SHALL continue to exchange messages only on the preferred connection.

#### Scenario: Both peers dial at the same time

- **WHEN** two peers establish connections to each other in both directions, and the mode configures both relays and direct IP, and the preferred connection is not already direct
- **THEN** each peer retains the connection it did not select for a bounded window
- **AND** each peer records the retention with its hold window
- **AND** message delivery continues on the preferred connection

#### Scenario: The preferred path is already direct

- **WHEN** a peer must choose between two connections and the preferred one already uses a direct path
- **THEN** the non-preferred connection is closed as before, because there is no path left to improve on

#### Scenario: The mode cannot attempt a direct path

- **WHEN** the configured mode configures no relays, or configures no direct-IP transports
- **THEN** no connection is retained, because the transport cannot start a traversal attempt in that mode

### Requirement: A retained candidate is temporary and bounded

A retained candidate SHALL be released on the first of: the preferred path becoming direct, the hold window elapsing, displacement by a newer candidate, the retained connection closing, or the session shutting down. Retention SHALL be bounded to a small fixed number of connections per contact.

#### Scenario: The preferred path becomes direct

- **WHEN** the preferred connection's selected path becomes a direct path while a candidate is retained
- **THEN** the candidate is released and the session remains `Connected`
- **AND** no message outcome, message identity, or connected duration is affected

#### Scenario: The hold window elapses

- **WHEN** the hold window expires while the preferred path is still not direct
- **THEN** the candidate is released and the session remains `Connected` on its preferred path

#### Scenario: The retained connection is lost

- **WHEN** a retained candidate closes on its own or is closed by the peer
- **THEN** it leaves the standby set without changing the contact's connection state and without scheduling a dial retry

#### Scenario: More candidates than the limit

- **WHEN** a session would retain more candidates than the configured limit for one contact
- **THEN** the oldest candidate is released and the newest is retained

### Requirement: Retention is observable and does not disturb the session

The transport SHALL record both the retention and the release of a candidate, including the hold window and the release reason. Retaining a candidate SHALL NOT create a second logical session, change the reported connection state, duplicate or discard a message, or alter the selected-path diagnostics of the preferred connection.

#### Scenario: Retention is recorded

- **WHEN** a session retains a candidate
- **THEN** the event names the connection, its direction, and the hold window

#### Scenario: Release is recorded with its cause

- **WHEN** a candidate is released
- **THEN** the event names the connection and the reason: the preferred path became direct, the hold window elapsed, the candidate was displaced, or the session ended

#### Scenario: Messages are unaffected

- **WHEN** a message is admitted while a candidate is retained
- **THEN** it is exchanged on the preferred connection under the existing delivery and receipt rules
- **AND** exactly one final delivery outcome is reported for it

#### Scenario: Diagnostics still describe the preferred path

- **WHEN** the contact details view is rendered while a candidate is retained
- **THEN** the reported selected path is the preferred connection's path, and no candidate path is presented
