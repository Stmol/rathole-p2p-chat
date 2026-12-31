## ADDED Requirements

### Requirement: Invitation output failure

Invitation creation SHALL report write or flush failures without panicking, undoing or repeating issuance.

#### Scenario: Closed invitation pipe

- **WHEN** stdout fails after the owner roster was saved or reused
- **THEN** the command exits unsuccessfully and identifies the retained roster and the output failure
