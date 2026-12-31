## ADDED Requirements

### Requirement: Retained owner evidence

Every owner bootstrap SHALL verify any retained roster as bounded canonical signed evidence for the pinned account and local primary endpoint before releasing the identity.

#### Scenario: Invalid owner state

- **WHEN** a CLI operation or TUI startup encounters an unreadable, malformed, invalidly signed or mismatched owner roster
- **THEN** bootstrap reports a roster error without exposing its contents, displaying an identity, changing permissions or replacing evidence

#### Scenario: No current invitation

- **WHEN** an otherwise consistent owner has no roster or the verified roster's import window has expired
- **THEN** bootstrap succeeds and any retained revision and withdrawals remain available for renewal

### Requirement: Account output failure

The account command SHALL report write and flush errors without panicking or repeating bootstrap.

#### Scenario: Closed account pipe

- **WHEN** the output stream fails after bootstrap
- **THEN** the command exits unsuccessfully with an output error and the account remains available on restart
