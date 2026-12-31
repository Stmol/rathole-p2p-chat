# sqlite-storage Specification

## Purpose

Preserve public identity evidence and local contact permissions in a consistent SQLite store across edits, failures and restarts.

## Requirements

### Requirement: Explicit database lifecycle

The repository SHALL create a versioned database only at a new explicit location. Opening an existing store SHALL verify the supported schema and committed state before releasing data. The repository SHALL handle only public identity and contact data.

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
