## MODIFIED Requirements

### Requirement: Explicit linked profile

The client SHALL allow `devices link <owner-npub>` only with a fresh matching signed roster naming the actual local device as a secondary. Initial linking SHALL reject existing contact permissions, signed contact history or owner rosters. A linked profile SHALL accept only its existing owner and reject stale or conflicting updates. Linking and restart SHALL preserve the installation's Iroh identity.

#### Scenario: Link and restart

- **WHEN** a clean requesting device imports the approved roster and restarts
- **THEN** its account command prints only the owner npub followed by a newline and its TUI shows the owner npub and linked role without a device ID
- **AND** the local transport identity still matches the requesting device independently of the displayed account
- **AND** it may approve contacts locally but cannot issue invitations, approve devices or revoke devices as the owner

#### Scenario: Unsafe replacement

- **WHEN** a user tries to link a different device, a different account on a linked profile or a profile with conflicting local state
- **THEN** the command fails without changing existing identity or permissions
