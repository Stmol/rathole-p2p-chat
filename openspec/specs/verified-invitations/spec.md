# verified-invitations Specification

## Purpose

Let a user confirm a Nostr account and its consenting Iroh endpoint through a private, signed invitation before granting local chat access.

## Requirements

### Requirement: Private invitation creation

The owner SHALL issue a local, account-signed Rathole device roster with independently verifiable consent for every active endpoint, a positive revision, issuance time and bounded import window. It SHALL preserve authorised devices and signed withdrawals on renewal without publishing data or changing contact permissions.

#### Scenario: An account owner creates an invitation

- **WHEN** the owner runs `rathole invite create`
- **THEN** stdout carries a single signed Nostr event for the owner's account, primary device and all authorised secondary devices with no private keys or network operations

#### Scenario: Reissue after restart

- **WHEN** the owner reissues an invitation
- **THEN** the new event advances the prior revision or reuses the same event within the same second
- **AND** an invalid stored roster or clock rollback cannot silently reset the owner's state

### Requirement: Strict offline verification

The client SHALL bound stdin to a single canonical invitation, verify its purpose, schema, event ID, author signature and each device signature, and reject future or expired imports. Diagnostics SHALL NOT echo untrusted input.

#### Scenario: Recipient inspects an invitation

- **WHEN** the recipient pipes a valid invitation to `rathole invite inspect`
- **THEN** the client displays the full author npub, device ID, revision, issuance and expiry without creating an identity or modifying permissions

#### Scenario: Invalid invitation

- **WHEN** the event is oversized, malformed, noncanonical, incorrectly scoped, outside its import window or lacks valid account or device proof
- **THEN** inspection and acceptance fail without adding contacts

### Requirement: Explicit account approval

The client SHALL grant signed roster permissions only through `rathole invite accept <expected-npub>` or `rathole discover add <identifier> <expected-npub> --relay <url>` when the signed author matches the explicitly supplied canonical npub. It SHALL reject self-approval, overlapping endpoint ownership, older revisions and conflicting events at the same revision.

#### Scenario: First approval

- **WHEN** a recipient accepts a valid invitation matching the independently confirmed npub
- **THEN** the approved public evidence persists separately from contacts.toml v1 and no reciprocal permission is implied

#### Scenario: Ambiguous ownership

- **WHEN** the endpoint is local or already authorised by another account or a device-only contact, or the author differs from the expected account
- **THEN** the client rejects the import without changing either contact store

#### Scenario: Existing approval

- **WHEN** an active contact's identical signed event is accepted again
- **THEN** no duplicate contact appears
- **AND** a lower revision or different event at the same revision cannot replace the accepted event

#### Scenario: Add a discovered contact

- **WHEN** the user supplies a verified name or npub and an independently confirmed matching npub to the add command
- **THEN** the client rechecks freshness and applies the same verified device approvals, restoration warnings and withdrawal history as an offline import

#### Scenario: Reject changed evidence

- **WHEN** a discovered account differs from the confirmed npub or a relay offers a stale revision relative to local history
- **THEN** the command leaves all chat permissions unchanged

#### Scenario: Unexpected lookup key

- **WHEN** the key supplied for discovery or resolved over HTTPS differs from the independently confirmed key
- **THEN** the add command fails before contacting the Nostr relay

### Requirement: Verified contacts in online chat

The client SHALL reverify stored evidence at startup, include approved endpoints in the normal authenticated Iroh allowlist, display the account association in the TUI and support persistent removal. Import expiry SHALL NOT revoke a previously approved contact.

#### Scenario: Mutual approval

- **WHEN** two profiles accept each other's invitations and start their clients
- **THEN** each sees the verified account and device in contact details and can exchange messages over existing Iroh chat

#### Scenario: Contact removal

- **WHEN** an accepted contact is removed
- **THEN** its endpoint loses local permission and remains removed after restart
- **AND** device-only contacts and unrelated verified contacts remain intact

#### Scenario: Invalid persisted evidence

- **WHEN** the stored evidence is corrupt, contradictory or invalidly signed
- **THEN** startup fails before granting access

#### Scenario: Concurrent edits

- **WHEN** a TUI holds the profile or a mutating offline operation is in progress
- **THEN** another TUI or conflicting offline mutation fails visibly without modifying contacts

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

### Requirement: Invitation output failure

Invitation creation SHALL report write or flush failures without panicking, undoing or repeating issuance.

#### Scenario: Closed invitation pipe

- **WHEN** stdout fails after the owner roster was saved or reused
- **THEN** the command exits unsuccessfully and identifies the retained roster and the output failure
