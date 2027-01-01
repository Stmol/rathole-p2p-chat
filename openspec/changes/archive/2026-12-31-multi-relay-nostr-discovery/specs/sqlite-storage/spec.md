## MODIFIED Requirements

### Requirement: Explicit database lifecycle

The repository SHALL create a versioned database only at a new explicit location. Opening an existing store SHALL verify the supported schema and committed state before releasing data. The repository SHALL handle only public identity and contact data, public discovery evidence and local discovery decisions.

#### Scenario: Isolated creation

- **WHEN** a caller creates a repository in a disposable directory and reopens it
- **THEN** it returns the committed public state without accessing runtime profile files, credentials, settings, messages or network services

#### Scenario: Interrupted or invalid database

- **WHEN** opening a missing, empty, version-zero, unsupported, structurally inconsistent, truncated or corrupt database
- **THEN** the operation fails visibly without initialization, repair or partial permissions
- **AND** attempting creation over an existing file cannot overwrite it

## ADDED Requirements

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
