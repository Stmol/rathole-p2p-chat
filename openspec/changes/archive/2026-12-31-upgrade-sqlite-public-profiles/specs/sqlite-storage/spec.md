## ADDED Requirements

### Requirement: Offline public profile upgrade

The client SHALL create fresh SQLite v5 stores and upgrade verified v4 atomically under exclusive profile and identity locks after adoption and earlier conversions. It SHALL reopen and compare the complete result before use. Conversion SHALL require no network, relay edits, credential changes or inferred consent.

#### Scenario: Roles and permissions survive

- **WHEN** an owner, linked or pending profile completes the upgrade
- **THEN** the account, endpoint, role proofs, private name, contacts, aliases, identifiers, counters, grants, withdrawals, removals, signed history, bindings and effective permissions survive unchanged wherever present
- **AND** no profile cache, profile approval, background consent or scheduled checks appear, even with existing address evidence

#### Scenario: Legacy retry on restart

- **WHEN** v4 has partial publication success, disabled destinations or interrupted attempts
- **THEN** only kind 32187 inherits the approved event, generation, targets, retry choice, consumed attempts, timing and acknowledgements
- **AND** restarting cannot send kind 0, reset a budget or restore withdrawn consent

#### Scenario: Failure before release

- **WHEN** verification fails, conversion is interrupted or the commit result is uncertain
- **THEN** the client releases no unverified decisions and reports the failure
- **AND** recovery accepts only an intact verified source for retry or a complete verified equivalent v5 without reimport or repair

### Requirement: Signed profile storage

SQLite SHALL store at most one current signed kind 0 event per account for self or an active verified friend. It SHALL verify the complete bounded event and its derived fields on load and before commit. Private names, aliases, grants and required verification history SHALL remain independent of profile data. Search text and candidate lists SHALL never be persisted.

#### Scenario: Approval and removal

- **WHEN** a candidate has verification evidence but no active grant
- **THEN** only required evidence can persist for that candidate until approval
- **AND** loss of the last grant removes the friend cache and refresh schedule while preserving required history

#### Scenario: Profile round trip

- **WHEN** a signed profile without a NIP-05 field is stored for an eligible account and reopened
- **THEN** its full event, optional name and display name, author, event ID, creation time and fetch time survive independently of address verification and publication

#### Scenario: Corrupt or ineligible entry

- **WHEN** an event fails authentication, exceeds limits, disagrees with derived columns or belongs to an ineligible account
- **THEN** the repository rejects the entire read or edit without echoing untrusted content

### Requirement: Independent publication records

SQLite SHALL bind owner consent, generation, exact signed bytes, event ID, retry policy and destinations independently to kind 0 and kind 32187. Each attempt and acknowledgement SHALL identify the approved kind, generation, event, relay and reservation. Draft and cache changes SHALL never rewrite approved bytes or enqueue work.

#### Scenario: Shared relay

- **WHEN** both kinds have distinct approvals targeting the same relay and one is withdrawn
- **THEN** only that kind loses permission and the other's bytes, destinations, retry budget and outcomes survive restart unchanged

#### Scenario: Late result

- **WHEN** a result belongs to another kind, generation, event, relay or superseded attempt
- **THEN** it cannot confirm or alter the current reservation and inconsistent stored relationships fail verification

### Requirement: Durable refresh decisions

SQLite SHALL retain explicit background refresh destinations separately from lookup settings and preserve each active verified friend's next eligible check and last result across restart. Neither device-only contacts nor removed contacts SHALL acquire schedules.

#### Scenario: Empty or failed check

- **WHEN** an empty result or failure and next eligible time are committed and the store reopens
- **THEN** each result remains distinguishable from a successful fetch and the stored time remains in effect
- **AND** adding a lookup relay cannot expand the approved set
