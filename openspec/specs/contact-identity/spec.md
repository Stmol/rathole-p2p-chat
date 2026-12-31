# contact-identity Specification

## Purpose

Keep a person's local identity and chosen alias independent of the devices currently allowed to contact this profile.

## Requirements

### Requirement: Stable local identity

Each contact SHALL have a persistent profile-local identity. A device-only contact SHALL own exactly one endpoint. A verified account SHALL have exactly one contact across all its approved endpoints and retained decisions, including when none remain active. Aliases SHALL be optional local display text and SHALL NOT confer authority.

#### Scenario: Rename and renew

- **WHEN** a user assigns the same alias to two contacts and approves a successor adding a device to one verified account
- **THEN** the two identities remain distinct after restart and the new device belongs to the existing verified contact with its alias intact
- **AND** clearing the alias changes neither ownership nor approval history

#### Scenario: Device-only display

- **WHEN** a device-only contact has no alias
- **THEN** the application provides a stable generic label across restart and list reordering without inferring an account

#### Scenario: Unsafe alias

- **WHEN** an alias contains terminal controls, is blank or exceeds its documented byte limit
- **THEN** the operation fails without rendering the input or changing committed decisions

### Requirement: Distinct grants

Every active grant SHALL identify one authenticated endpoint, one owning contact and one unique grant instance. A continuous grant SHALL retain its instance across edits and restarts. A replacement or regrant SHALL receive a fresh instance, even for the same owner.

#### Scenario: Reassigned endpoint

- **WHEN** A loses a grant and a new explicit decision grants that endpoint to B
- **THEN** the verified ownership lookup returns only B and a different grant instance
- **AND** the old grant cannot authorise an operation on B

#### Scenario: Same contact again

- **WHEN** A regains the endpoint through valid later approval
- **THEN** A retains its contact identity with a fresh grant instance distinct from both preceding grants
- **AND** an unaffected continuously approved device keeps its original instance

### Requirement: Contact revocation

Whole-contact removal SHALL disable all its grants together, prevent new admissions and retire affected sessions, including reconnects. Failed cleanup SHALL NOT restore permissions. Removing one signed grant SHALL leave other grants intact. Retained evidence alone SHALL NOT authorise access.

#### Scenario: Reconnecting friend

- **WHEN** a friend is removed with one endpoint connected and another reconnecting and session cleanup fails
- **THEN** the failure is reported and neither endpoint can gain admission under the removed grants, including after restart
- **AND** unrelated grants remain committed

#### Scenario: Replayed approval after removal

- **WHEN** an account has no remaining grants and the last event is replayed
- **THEN** the account retains its identity and history without regaining access
- **AND** explicit approval of an eligible newer roster uses that same identity
