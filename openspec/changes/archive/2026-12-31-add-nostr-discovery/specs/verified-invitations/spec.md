# Spec Delta

## MODIFIED Requirements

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
