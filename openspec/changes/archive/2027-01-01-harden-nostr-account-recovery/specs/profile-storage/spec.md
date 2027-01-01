## ADDED Requirements

### Requirement: Isolated migration construction

New imports SHALL construct SQLite outside the recognized staging path until committed. Recovery SHALL reject ambiguous prior artifacts and report safe recovery categories.

#### Scenario: Process dies during construction
- **WHEN** the process exits before the staging file is published
- **THEN** restart can rebuild from verified unchanged sources without reading abandoned scratch data

#### Scenario: Lost database
- **WHEN** the adopted database is absent
- **THEN** interactive startup identifies the missing database without exposing the profile path
