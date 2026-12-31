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

The only user-facing approval commands SHALL remain `rathole invite accept <expected-npub>` and `rathole discover add <identifier> <expected-npub> --relay <url>`. Both SHALL require an explicitly supplied canonical npub matching the signed author. All approvals SHALL reject self-approval, overlapping active ownership, older revisions and conflicting events at the same revision. Only a separate confirmed conversion decision SHALL replace an existing device-only permission.

#### Scenario: First approval

- **WHEN** a recipient accepts a valid invitation matching the independently confirmed npub
- **THEN** the approved public evidence persists separately from contacts.toml v1 and no reciprocal permission is implied

#### Scenario: Ambiguous ownership

- **WHEN** an endpoint is local or authorised by another account, the author differs from the expected account, or an active roster endpoint belongs to a device-only contact without a valid confirmed conversion
- **THEN** the client rejects the import without changing either contact store
- **AND** neither approval command treats supplying the expected npub as conversion consent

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

### Requirement: Invitation output failure

Invitation creation SHALL report write or flush failures without panicking, undoing or repeating issuance.

#### Scenario: Closed invitation pipe

- **WHEN** stdout fails after the owner roster was saved or reused
- **THEN** the command exits unsuccessfully and identifies the retained roster and the output failure

### Requirement: Reviewed conversion

The application SHALL require independent author confirmation and a separate explicit decision bound to the exact fresh verified event, full account key, existing contact, grant and all proposed permissions. Exactly one active roster endpoint MUST match one device-only contact. The account MUST have no other contact, including retained history. Conversion SHALL replace the independent permission atomically with the approved signed grants.

#### Scenario: Single matching secondary

- **WHEN** a confirmed decision links the existing secondary after review of its contact, full npub, primary, other devices and withdrawals
- **THEN** the original contact identity and alias survive with the approved roster and fresh signed grants
- **AND** accepting a successor withdrawing that secondary leaves no independent permission for it after restart or replay

#### Scenario: Possible merge

- **WHEN** multiple device-only contacts match, a different verified contact owns an active endpoint, the account already has a contact or only a withdrawn endpoint matches
- **THEN** conversion fails without merging, relinking or deleting contacts

#### Scenario: Incomplete or stale consent

- **WHEN** review is cancelled, the proof expires, evidence changes, the reviewed decisions become stale or the transaction rolls back
- **THEN** conversion grants no permission and preserves existing decisions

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
