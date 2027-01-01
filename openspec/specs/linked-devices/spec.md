# linked-devices Specification

## Purpose

Authorise additional Iroh installations under a single Nostr account while retaining signing authority on the original device.

## Requirements

### Requirement: Offline enrolment

The secondary SHALL produce an owner-specific request with signed device consent. Only the owner SHALL approve the independently confirmed endpoint and issue an updated signed roster. All exchanged documents SHALL be bounded, canonical and public.

#### Scenario: Approve a requested endpoint

- **WHEN** a secondary runs `devices request <owner-npub>` and the owner supplies that request on stdin to `devices approve <expected-peer>`
- **THEN** the owner verifies consent, account and expected endpoint and returns a signed roster retaining the primary and all existing approved devices
- **AND** no account secret is transferred

#### Scenario: Request pending

- **WHEN** a clean profile requests a link
- **THEN** the client atomically pins the owner and device before releasing consent and permits retries and linking only for that same pair
- **AND** until linked, ordinary bootstrap refuses account display, TUI, local contact changes and roster signing

#### Scenario: Invalid request

- **WHEN** the request is malformed, signed for another account, fails device verification, conflicts with the expected peer or exceeds roster limits
- **THEN** approval fails without modifying the roster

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

### Requirement: Owner withdrawal

The owner SHALL be able to list devices and revoke a secondary by writing a newer signed state to stdout for manual distribution. A client retaining the latest signed state SHALL reject restoration of a withdrawn device through replay of an old request or roster.

#### Scenario: Revoke a secondary

- **WHEN** the owner runs `devices revoke <peer>` for an authorised secondary
- **THEN** the returned and stored roster excludes that endpoint and records the withdrawal
- **AND** `devices list` shows the current roster after restart without contacting any network service

#### Scenario: Invalid withdrawal or replay

- **WHEN** the owner tries to revoke the primary, revoke an unknown endpoint or approve a previously revoked endpoint again
- **THEN** the command rejects the operation and preserves the accepted state

### Requirement: Device command output failure

Device commands SHALL report write or flush failures without panicking, replaying or rolling back completed operations.

#### Scenario: Failed report after persistence

- **WHEN** reporting fails after a request is pinned, a profile is linked or an approval or withdrawal is stored
- **THEN** the command exits unsuccessfully and identifies the completed operation and output error
- **AND** the durable result remains available after restart

#### Scenario: Incomplete listing

- **WHEN** output fails during device listing
- **THEN** the command exits unsuccessfully with a listing error
