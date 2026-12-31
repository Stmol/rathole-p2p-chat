# Spec Delta

## MODIFIED Requirements

### Requirement: Private invitation creation

The owner SHALL issue a local, account-signed Rathole device roster with independently verifiable consent for every active endpoint, a positive revision, issuance time and bounded import window. It SHALL preserve authorised devices and signed withdrawals on renewal without publishing data or changing contact permissions.

#### Scenario: An account owner creates an invitation

- **WHEN** the owner runs `rathole invite create`
- **THEN** stdout carries a single signed Nostr event for the owner's account, primary device and all authorised secondary devices with no private keys or network operations

#### Scenario: Reissue after restart

- **WHEN** the owner reissues an invitation
- **THEN** the new event advances the prior revision or reuses the same event within the same second
- **AND** an invalid stored roster or clock rollback cannot silently reset the owner's state

## ADDED Requirements

### Requirement: Explicit roster updates

A friend SHALL apply a complete newer signed roster only after explicit account approval. It SHALL reject duplicate endpoints, invalid consents, ownership conflicts, changed primary identity, loss of prior withdrawals and reactivation of revoked devices. Approval SHALL preserve local revision history even after removal.

#### Scenario: Review restored permissions

- **WHEN** a friend accepts a newer roster restoring previously removed local grants
- **THEN** before saving, stderr lists active and revoked IDs and identifies the local grants being restored

#### Scenario: One-device compatibility

- **WHEN** an earlier single-device invitation or approved contact is read
- **THEN** its endpoint retains the original device-specific meaning and the existing import window and permission rules apply

#### Scenario: Withdrawal reaches a friend

- **WHEN** a friend accepts a newer valid roster withdrawing a secondary
- **THEN** the withdrawn device loses permission on that profile and cannot return through replay
- **AND** other friends who have not applied the update retain their local decisions

#### Scenario: Local removal and repeated import

- **WHEN** the recipient removes one endpoint from an approved roster and later imports the identical event again
- **THEN** the removed endpoint stays disabled while other approved endpoints remain usable

### Requirement: Per-device chat delivery

Each active approved endpoint SHALL be separately selectable with its verified account and device ID. Outbound messages SHALL target only the selected Iroh device, including during reconnect and uncertain delivery.

#### Scenario: Two approved devices online

- **WHEN** a friend selects a linked device and sends a message while the primary is also connected
- **THEN** only the selected device receives that message and the primary receives no copy
