# sqlite-storage Specification

## Purpose

Preserve public identity evidence and local contact permissions in a consistent SQLite store across edits, failures and restarts.

## Requirements

### Requirement: Explicit database lifecycle

The repository SHALL create a versioned database only at a new explicit location. Opening an existing store SHALL verify the supported schema and committed state before releasing data. The repository SHALL handle only public identity and contact data, public discovery evidence and local discovery decisions.

#### Scenario: Isolated creation

- **WHEN** a caller creates a repository in a disposable directory and reopens it
- **THEN** it returns the committed public state without accessing runtime profile files, credentials, settings, messages or network services

#### Scenario: Interrupted or invalid database

- **WHEN** opening a missing, empty, version-zero, unsupported, structurally inconsistent, truncated or corrupt database
- **THEN** the operation fails visibly without initialization, repair or partial permissions
- **AND** attempting creation over an existing file cannot overwrite it

### Requirement: Public identity continuity

The repository SHALL retain one canonical account pin, local endpoint and role with matching verified evidence. It SHALL preserve the latest signed revision and withdrawals where present. It SHALL reject inconsistent local state without assuming owner authority.

#### Scenario: Valid role evidence

- **WHEN** an owner with or without a signed primary roster, a pending device with a signed request or a linked secondary with a signed roster is stored and reopened
- **THEN** the pin, local endpoint, role and canonical evidence round-trip unchanged
- **AND** pending state carries no contact permissions or approval history

#### Scenario: Mismatched role

- **WHEN** the local proof is missing where required, names another account or places the device in the wrong role
- **THEN** validation fails without returning an identity or permissions

### Requirement: Verified local permissions

The repository SHALL reverify bounded canonical evidence and local decisions on read and before committing edits. It SHALL derive permissions from device-only entries and explicitly approved subsets of signed rosters. Each authenticated endpoint SHALL have at most one active owner across both sources.

#### Scenario: Combined decisions after restart

- **WHEN** a database contains device-only contacts and previously approved signed rosters whose import windows have expired
- **THEN** the same permissions and associations survive restart, including local removals
- **AND** expiry alone neither grants nor removes access

#### Scenario: Invalid evidence or decisions

- **WHEN** an identifier or proof is noncanonical, a signature or consent is invalid, an approval lacks matching evidence, or a grant names an absent or withdrawn endpoint
- **THEN** the entire operation fails without exposing a partial result or echoing untrusted documents

#### Scenario: Ambiguous ownership

- **WHEN** a change duplicates a friend account, approves the local account or endpoint, or assigns an active endpoint twice, including under alternate spellings
- **THEN** the repository rejects the conflict and preserves the prior committed state

### Requirement: Retained approval history

The repository SHALL retain the last accepted signed event even after all local grants are removed. A change to signed evidence SHALL respect existing successor rules. Only explicit approval of a valid newer roster can restore removed signed grants.

#### Scenario: Removal followed by replay

- **WHEN** a locally removed device appears in a replay of the same event, an older revision or a conflicting event at the same revision
- **THEN** the removed grant stays disabled and the last accepted revision remains intact

#### Scenario: Signed withdrawal

- **WHEN** an approved successor withdraws a secondary
- **THEN** its signed withdrawal and loss of permission persist together after restart
- **AND** a later roster changing the primary, dropping a prior withdrawal or reactivating a withdrawn endpoint is rejected

### Requirement: Atomic single-writer updates

The repository SHALL serialize writes and expose only complete committed decisions. It SHALL report contention and storage failures with operation context. An uncertain commit SHALL require reopening and verifying persisted state before relying on the result.

#### Scenario: Concurrent writes

- **WHEN** another connection holds a write transaction
- **THEN** the competing edit fails visibly without overwriting the first writer's decisions

#### Scenario: Stale writer

- **WHEN** another process commits a removal after a caller reads the previous state
- **THEN** applying a stale edit cannot overwrite that removal or drop newer evidence

#### Scenario: Interrupted update

- **WHEN** an operation fails between related writes before commit
- **THEN** reopening returns the complete previous state
- **AND** a successful commit instead returns the complete new state after reopening

### Requirement: Verified contact schema upgrade

The profile SHALL upgrade a fully verified SQLite v1 store to v2 under exclusive profile and identity locks, after completing any pending adoption. The change SHALL preserve role, identity, canonical evidence, highest accepted revisions, withdrawals, removed grants and effective ownership. Only a verified complete result SHALL be released.

#### Scenario: Mixed decisions

- **WHEN** v1 contains independent devices, partial approvals, expired accepted evidence and an account with all grants removed
- **THEN** each independent device and each retained account receives a separate contact, even where an inactive historical endpoint matches a current device-only grant
- **AND** every active endpoint retains exactly its prior source of permission and repeated startup preserves all assigned identities

#### Scenario: Interrupted upgrade

- **WHEN** the upgrade is interrupted before commit or its commit outcome is uncertain
- **THEN** the client reopens under lock and verifies either the complete prior v1 or the complete equivalent v2 before using or retrying any decision
- **AND** an unrecognised result stops bootstrap without reimport, repair or credential changes

#### Scenario: Unsupported or invalid source

- **WHEN** the version, exact schema, local identity, role, evidence or permissions fail verification
- **THEN** the upgrade fails visibly without rewriting the source or releasing permissions

### Requirement: Verified contact relationships

SQLite SHALL store stable contact identities, optional local aliases and distinct grant instances with unique verified account and active endpoint ownership. The repository SHALL validate the complete relationships and signed evidence on read and before commit. Pending profiles SHALL contain no contacts or grant history.

#### Scenario: Inconsistent ownership

- **WHEN** a contact, account or grant reference is missing, duplicated, misclassified or inconsistent with verified membership
- **THEN** no partial result is returned and any proposed edit fails atomically

#### Scenario: Reviewed state changed

- **WHEN** a reviewed endpoint is removed and regranted to the same contact before saving
- **THEN** the stale decision fails without replacing the new grant even if the account and endpoint still match

### Requirement: Discovery persistence

Under exclusive locks the client SHALL upgrade verified v2 to v3 atomically, preserving all prior decisions. It SHALL retain authenticated discovery observations separately from accepted grants, store verified address associations against the pinned contact and record publication consent, signed event, relay, attempts and acknowledgements before exposing their respective outcomes.

#### Scenario: Upgrade recovery

- **WHEN** the upgrade is interrupted or its commit is uncertain
- **THEN** reopening under lock accepts only verified original or equivalent upgraded state with unchanged identities, roles, contact and grant IDs, aliases, evidence and removals and no inferred consent

#### Scenario: Interrupted submission

- **WHEN** a process exits after reserving a send but before persisting its matching positive acknowledgement
- **THEN** the send consumes one attempt, remains unconfirmed and cannot resume until eligibility and remaining budget are checked

#### Scenario: Corrupt or stale decisions

- **WHEN** persisted evidence fails authentication, a binding points to the wrong account or acknowledgement references an unrelated attempt
- **THEN** the client rejects inconsistent storage before releasing state or sending traffic
- **AND** an obsolete operation cannot overwrite a newer decision

### Requirement: Local profile name

SQLite SHALL retain at most one optional local display name for the pinned profile, validated on write and load as nonblank UTF-8 of at most 128 bytes under the local alias control and separator restrictions. Pending profiles SHALL remain unnamed. A name edit SHALL preserve every other decision.

#### Scenario: Name round trip

- **WHEN** a primary or linked profile saves or changes its local name and restarts
- **THEN** the exact text survives independently of contact aliases, role evidence, grants, search preferences and publication consent

#### Scenario: Invalid stored name

- **WHEN** stored text is malformed, blank, oversized, contains forbidden controls or conflicts with the role
- **THEN** verification fails before exposing the profile or dispatching work without echoing the value or repairing it

### Requirement: Verified local profile upgrade

The client SHALL atomically upgrade verified SQLite v3 to v4 under the profile and identity locks, after prior adoption and upgrades. It SHALL preserve all prior data and initialise the name as absent without inferring any publication decision.

#### Scenario: Fresh, adopted and existing stores

- **WHEN** a fresh, legacy or previously adopted profile reaches v4
- **THEN** reopening verifies the same account, role proofs, contact and grant identities, aliases, withdrawals, removals, discovery evidence, address bindings, consent, attempts and acknowledgements where present
- **AND** adoption markers and credentials retain their existing meaning

#### Scenario: Interrupted upgrade

- **WHEN** upgrading v3 fails or the commit result is uncertain
- **THEN** reopening under lock accepts only verified original v3 for retry or complete equivalent v4 for use
- **AND** an unrecognised result stops bootstrap without reinitialisation or traffic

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
