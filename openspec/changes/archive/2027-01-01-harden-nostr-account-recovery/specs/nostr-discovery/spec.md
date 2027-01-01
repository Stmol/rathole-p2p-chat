## ADDED Requirements

### Requirement: Safe publication interruptions

A failed Stop SHALL suspend dispatch for the affected kind in the session until a verified stop. Other kinds SHALL remain independent. A future roster revision SHALL block roster publication while allowing chat and Stop. Due targets in a round SHALL be reserved atomically.

#### Scenario: Withdrawal cannot commit
- **WHEN** a failed Stop leaves the prior approval intact
- **THEN** no new attempt starts for that kind and Profile warns that restart may resume work

#### Scenario: Clock correction
- **WHEN** a published roster is ahead of local time
- **THEN** Profile reports the clock issue without blocking local chat

#### Scenario: Reservation failure
- **WHEN** one reservation in a round fails
- **THEN** no target in that transaction consumes an attempt
