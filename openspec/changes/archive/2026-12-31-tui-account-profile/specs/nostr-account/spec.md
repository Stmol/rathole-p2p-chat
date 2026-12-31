## ADDED Requirements

### Requirement: Private TUI setup

The first TUI launch without a local name SHALL offer offline name entry and a path to chat without publication. A local name SHALL convey neither a verified address nor searchability and SHALL stay out of public events, sharing and chat frames.

#### Scenario: Clean launch offline

- **WHEN** a new owner starts the TUI with Nostr unavailable
- **THEN** setup offers a display name with public discovery off and explains the name is local
- **AND** continuing privately saves the name, uses no Nostr service and retains the account and name on restart

#### Scenario: Skip or opt in

- **WHEN** a user dismisses setup on an unnamed profile
- **THEN** chat remains accessible and Profile offers name entry without changing permissions or publication decisions
- **AND** a primary choosing discovery during setup proceeds to separate publication review with no implied consent

#### Scenario: Invalid edit or persistence failure

- **WHEN** an invalid name is entered or a save fails
- **THEN** the TUI reports the problem without echoing rejected data, never claims an unverified save and initiates no publication

### Requirement: Accessible account profile

The TUI SHALL offer keyboard access to Profile, the full account npub, device role, local name editing and permitted sharing and publication actions. Profile and its associated prompts, notifications and clipboard outputs SHALL expose no raw transport IDs, keys other than public account identifiers, or unsafe control sequences.

#### Scenario: Narrow review

- **WHEN** the user navigates Profile by keyboard on a narrow terminal
- **THEN** the full key, exact URLs, warnings and controls remain reachable by wrapping or scrolling, or confirmation is blocked behind a resize prompt
- **AND** leaving Profile restores prior focus and keeps the conversation and draft intact

#### Scenario: Linked account

- **WHEN** a linked user opens Profile
- **THEN** it shows the owner's npub, identifies the linked role and allows local naming and sharing
- **AND** it explains that the primary controls publication without claiming knowledge of its remote status or enabling owner actions
