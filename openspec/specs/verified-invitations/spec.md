# verified-invitations Specification

## Purpose

Let a user confirm a Nostr account and its consenting Iroh endpoint through a private, signed invitation before granting local chat access.

## Requirements

### Requirement: Private invitation creation

The client SHALL issue a local, account-signed Rathole device roster with independently verifiable device consent, a positive revision, issuance time and bounded import window. It SHALL NOT publish this data or change contact permissions during creation.

#### Scenario: An account owner creates an invitation

- **WHEN** the owner runs `rathole invite create`
- **THEN** stdout carries a single signed Nostr event for the owner's account and current device with no private keys or network operations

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

The client SHALL only grant local chat permission through `rathole invite accept <expected-npub>` when the signed author matches the explicitly supplied canonical npub. It SHALL reject self-approval, overlapping endpoint ownership, older revisions and conflicting events at the same revision.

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
