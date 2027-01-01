# profile-storage Specification

## Purpose

Adopt a single verified store for public identity and contact decisions without losing permissions, local removals or signed withdrawal history.

## Requirements

### Requirement: Profile-scoped adoption

Fresh and existing profiles SHALL use one verified SQLite database in the selected data directory after adoption. Adoption SHALL leave settings and their adoption marker, credential storage, command interfaces and wire formats unchanged.

#### Scenario: New installation

- **WHEN** an identity-dependent operation initializes a fresh normal or development profile
- **THEN** restart reuses the same device, account and public database without creating legacy permission documents

#### Scenario: Inspection without identity

- **WHEN** help, version, placeholder commands, relay inspection, invitation inspection or discovery lookup run
- **THEN** they neither initialize identity nor start migration

### Requirement: Equivalent legacy decisions

Before cutover the client SHALL validate supported legacy data, preserve a restricted local backup of public documents, reopen the candidate database and compare public identity, signed evidence and effective decisions for every endpoint. Ambiguity SHALL stop adoption. The client SHALL NOT copy credentials to public storage, backups or diagnostics.

#### Scenario: Mixed profile

- **WHEN** migration reads contacts.toml v1, friends.json v1 or v2, a valid role marker and applicable owner history
- **THEN** device-only contacts retain their authenticated endpoint and remain unlinked
- **AND** account associations, accepted events, revisions, withdrawals, active grants and partial or complete removals match after reopening, even for expired historical events

#### Scenario: Conflicting input or mismatched candidate

- **WHEN** a proof is invalid, an endpoint has competing active owners, the backup fails or the reopened result differs from the verified source
- **THEN** migration reports the failure and leaves original authority intact without exposing candidate permissions

### Requirement: Serialized adoption

The client SHALL acquire the profile lock before the identity lock for adoption and hold both through verification and cutover. It SHALL preserve serialized account initialization and exclusive profile mutation without lock inversion or recursive acquisition.

#### Scenario: Account inspection races adoption

- **WHEN** an account process and a migrating process compete with either acquiring the identity lock first
- **THEN** neither observes a partial role, replaces credentials or deadlocks
- **AND** successful inspections identify the same account and unresolved contention is reported visibly

#### Scenario: Concurrent first use

- **WHEN** two account commands start on an unused profile
- **THEN** both succeed with the same account and leave one verified database

### Requirement: Recoverable authority switch

The client SHALL record durable adoption progress and resume only recognized states. It SHALL make a verified switch once and reject unrecognized staging data, contradictory evidence or a missing or invalid adopted store. It SHALL NOT recover permissions from stale legacy documents after adoption.

#### Scenario: Interrupted migration

- **WHEN** a process stops during backup, staging, verification, installation or retirement
- **THEN** restart either finishes from verified matching evidence or reports an actionable error without exposing incomplete state
- **AND** repeated startup cannot duplicate grants or repeat a completed import

#### Scenario: Lost database after adoption

- **WHEN** the adopted database disappears or fails verification while credentials or legacy copies remain
- **THEN** bootstrap fails without recreating a database, changing credentials or reviving earlier permissions

### Requirement: Single runtime authority

All identity, roster and contact operations SHALL read and commit public decisions through the adopted database. The live allowlist SHALL reflect verified committed decisions only. Uncertain writes SHALL require reconciliation under lock before further use or retry. Failed cleanup SHALL NOT restore revoked access.

#### Scenario: Current workflows

- **WHEN** chat edits, invitation or discovery approvals, owner issuance, device approval, withdrawal or linking succeed
- **THEN** the same public decisions survive restart without dual writes or automatic publication
- **AND** output failure after commit cannot repeat or reverse the operation

#### Scenario: Uncertain edit

- **WHEN** the client cannot determine whether a removal committed
- **THEN** it reports the uncertainty and verifies the authoritative store before continuing
- **AND** it stops affected access if the result cannot be established

### Requirement: Isolated migration construction

New imports SHALL construct SQLite outside the recognized staging path until committed. Recovery SHALL reject ambiguous prior artifacts and report safe recovery categories.

#### Scenario: Process dies during construction
- **WHEN** the process exits before the staging file is published
- **THEN** restart can rebuild from verified unchanged sources without reading abandoned scratch data

#### Scenario: Lost database
- **WHEN** the adopted database is absent
- **THEN** interactive startup identifies the missing database without exposing the profile path
