# Spec Delta

## ADDED Requirements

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
