# Spec Delta

## MODIFIED Requirements

### Requirement: Per-device chat delivery

For each manual send the client SHALL choose one locally approved, connected device of the selected contact before admission. Among grants without outstanding UnknownContact it SHALL prefer the contact's last successful destination if eligible, then the signed primary, then the lowest canonical peer ID. The client SHALL bind the admitted message ID to that destination and SHALL NOT copy, reroute or replay the message.

#### Scenario: Two approved devices online

- **WHEN** a friend sends with both devices connected and no prior exchange or rejection
- **THEN** only the primary receives the message
- **AND** after a successful exchange with the secondary while the primary is offline, the next manual send with both online goes only to that secondary

#### Scenario: Deterministic alternatives

- **WHEN** neither the last successful destination nor the primary is eligible and multiple unrejected secondaries are connected
- **THEN** the same lowest canonical peer ID wins regardless of connection order or display labels
- **AND** a device-only contact can use only its own connected grant

#### Scenario: No admission

- **WHEN** no device is connected or the chosen grant disconnects, changes or refuses admission before the queue accepts the message
- **THEN** the sender sees a refusal and retains the text for manual retry
- **AND** no other device is attempted and reconnect sends nothing

#### Scenario: Lost receipt or withdrawal

- **WHEN** a device accepts the text but the sender loses the receipt, disconnects or withdraws that grant before learning the outcome
- **THEN** the unresolved submission ends as Unconfirmed even if another device is connected
- **AND** neither recovery nor reapproval triggers another exchange

## ADDED Requirements

### Requirement: Manual sends after reciprocal rejection

Only a matching Rejected(UnknownContact) SHALL move that grant to the back of the rejection order. If all connected grants have rejected the sender, the client SHALL explain the approval requirement and permit a manual send to the earliest outstanding rejection among them. Only a matching Accepted SHALL clear that grant's rejection and establish the last successful destination. This in-memory state SHALL survive reconnect and transport replacement for continuous grants.

#### Scenario: Three profiles with asymmetric approval

- **WHEN** Alice has approved both Bob devices, only the secondary approves Alice and both are connected without prior exchanges
- **THEN** Alice's first manual send reaches only the primary, shows “This device has not approved you” on rejection and produces no automatic second send
- **AND** even after primary reconnect, the next manual send reaches only the secondary and can be Delivered
- **AND** after disconnecting the secondary and approving Alice on the primary, a new manual send to the connected primary succeeds and the primary remains preferred when both reconnect

#### Scenario: Both devices reject

- **WHEN** neither Bob device approves Alice and both are connected before each send from a fresh session
- **THEN** successive manual attempts after each matching rejection target primary, secondary, primary, secondary
- **AND** a disconnected older rejection is skipped without losing its place, and a fresh rejection moves the attempted grant behind the others

#### Scenario: Evidence that cannot establish reciprocal approval

- **WHEN** a grant reconnects, delivers inbound text, loses a receipt, returns a different rejection code or provides a mismatched receipt
- **THEN** none of those events changes the rejection order or establishes a successful destination
- **AND** a fresh grant to the same endpoint inherits neither preference nor rejection
