## ADDED Requirements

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
