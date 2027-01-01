## ADDED Requirements

### Requirement: Trusted Unix settings

Settings reads SHALL reject foreign ownership and group or other write access on the settings directory or file and verify the opened file identity.

#### Scenario: Writable configuration
- **WHEN** a settings file or its directory allows group writes on Unix
- **THEN** inspection and adoption reject it before applying the policy
