## MODIFIED Requirements

### Requirement: Explicit account approval

Only `rathole invite accept <expected-npub>`, `rathole discover add <identifier> <expected-npub> --relay <url>` and explicit TUI review SHALL grant account access. Both commands SHALL require a supplied canonical npub matching the signed author. All paths SHALL reject self-approval, overlapping ownership, older revisions and same-revision conflicts. Only separate confirmed conversion SHALL replace a device-only grant.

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

#### Scenario: Trusted public identifier

- **WHEN** a friend supplies an npub or nprofile through a trusted channel
- **THEN** one entry supplies the expected account independently of lookup and the TUI requires explicit confirmation of the matching full key and exact devices before granting access

#### Scenario: Address lookup

- **WHEN** a name resolves to a key with a matching signed profile
- **THEN** the TUI requires an independent comparison of the full canonical npub with the friend before enabling approval
- **AND** neither address verification, a short key nor accepting a relay hint satisfies that check

#### Scenario: Separate conversion

- **WHEN** exactly one eligible device-only contact matches an active device
- **THEN** the TUI identifies the existing contact and all proposed permissions and requires a distinct Link confirmation under Reviewed conversion
- **AND** cancelling preserves the original permission and no ordinary Add action can replace it

#### Scenario: Obsolete approval

- **WHEN** the request, local decisions, verified history, account or selected policy changed or the import window closed before confirmation
- **THEN** the client refuses the old review without changing grants, including previously approved grants
- **AND** a replacement roster requires a fresh review showing the differences and new confirmation

### Requirement: Explicit roster updates

A friend SHALL apply a complete newer signed roster only after explicit account approval. It SHALL reject duplicate endpoints, invalid consents, ownership conflicts, changed primary identity, loss of prior withdrawals and reactivation of revoked devices. Approval SHALL preserve local revision history even after removal.

#### Scenario: Review restored permissions

- **WHEN** a friend accepts a newer roster restoring previously removed local grants through either CLI command
- **THEN** before saving, stderr lists active and revoked IDs and identifies the local grants being restored

#### Scenario: Interactive update

- **WHEN** the user reviews a roster in the TUI
- **THEN** before confirmation the user sees the full npub, revision, expiry, primary, active and withdrawn devices, gains and losses of access and an explicit warning identifying each locally removed grant that would return
- **AND** distinguishable local device labels replace raw transport IDs and confirmation stays unavailable if essential information cannot be inspected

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
