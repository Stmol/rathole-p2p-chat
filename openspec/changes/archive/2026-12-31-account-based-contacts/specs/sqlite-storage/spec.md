# Spec Delta

## ADDED Requirements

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
