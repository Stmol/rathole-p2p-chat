## ADDED Requirements

### Requirement: Device command output failure

Device commands SHALL report write or flush failures without panicking, replaying or rolling back completed operations.

#### Scenario: Failed report after persistence

- **WHEN** reporting fails after a request is pinned, a profile is linked or an approval or withdrawal is stored
- **THEN** the command exits unsuccessfully and identifies the completed operation and output error
- **AND** the durable result remains available after restart

#### Scenario: Incomplete listing

- **WHEN** output fails during device listing
- **THEN** the command exits unsuccessfully with a listing error
