# Spec Delta

## MODIFIED Requirements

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

## ADDED Requirements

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
