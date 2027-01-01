# Spec Delta

## ADDED Requirements

### Requirement: Signed names during friend lookup

Interactive friend search SHALL request kind 0 and the Rathole roster for the same key concurrently on approved relays under the existing deadline and cancellation policy. A public name SHALL require a bounded, authenticated, non-future profile for that account, with a unique latest event ID confirmed by a complete subscription against retained history. Only address lookup SHALL require the matching NIP-05 proof.

#### Scenario: Key with a display name

- **WHEN** a user approves the search destinations for an npub or nprofile and a relay confirms a signed display_name without nip05 and a valid roster
- **THEN** review shows the public name and full account key before granting access
- **AND** the lookup contacts no address domain or unapproved relay

#### Scenario: Optional profile unavailable

- **WHEN** a key search confirms the roster but the profile is missing, unavailable, unsafe, conflicting, malformed, future dated or lacks matching completion
- **THEN** the roster stays reviewable with the profile outcome disclosed and no unconfirmed name presented as a fresh result
- **AND** an older profile cannot supersede stronger authenticated evidence

#### Scenario: Evidence capacity determines the selected subscriptions

- **WHEN** direct lookup has capacity for every roster subscription under Concurrent search and evidence but insufficient capacity to include every optional profile subscription
- **THEN** the client excludes optional profiles before dispatch, explains the omission and queries only rosters
- **AND** if mandatory subscriptions cannot fit, including both kinds for address search, the request fails before network access

#### Scenario: Address selects the key

- **WHEN** a user searches by address
- **THEN** only a successful HTTPS mapping permits querying the matching key and both subscriptions share the remaining deadline
- **AND** a missing, mismatched or disputed signed address blocks verification regardless of any public name, and a new address approval requires independent comparison of the full key

### Requirement: Friend profile lifetime

The client SHALL keep candidate names outside the friend cache until approval. A user-requested lookup for an active account MAY update the signed profile independently of any device decision. Profile data SHALL never grant access, rewrite a private alias or establish an address by itself.

#### Scenario: New friend or device conversion

- **WHEN** a search offers a signed profile for an account without active grants
- **THEN** cancelling leaves no friend cache entry and only required signed history may persist
- **AND** confirming a new friend or linking an independent contact saves the eligible profile with the reviewed grants and restores the name on restart

#### Scenario: Existing friend

- **WHEN** the user reviews destinations and refreshes devices for a pinned friend
- **THEN** a confirmed rename or removal of public name fields updates the same contact even when the roster is unchanged or new device permissions remain unapproved
- **AND** grants, local alias, live conversation and pending submissions remain unchanged by the name update

#### Scenario: Interrupted or unsolicited lookup

- **WHEN** a profile opens, upgrades, loses a contact or cancels an outstanding request
- **THEN** startup and upgrade do not initiate friend name searches without separate background consent and obsolete results cannot repopulate the cache, restore a badge or change permissions

## MODIFIED Requirements

### Requirement: Interactive refresh

Users SHALL be able to refresh devices and public names by pinned key independently of address availability and recheck a bound address. Refresh SHALL expose pending device changes without applying any change to permissions automatically.

#### Scenario: Pending devices

- **WHEN** a refresh finds a new device or a withdrawal
- **THEN** the TUI offers the differences for explicit account approval and communicates that the current local grants remain until the user applies the update or removes access

#### Scenario: Verification interrupted

- **WHEN** a stored address lacks a current verification after restart or rechecking times out
- **THEN** the association remains with Verification unavailable and no verified badge until the same mapping and signed latest profile are verified again

#### Scenario: Signed address disappears

- **WHEN** a newer signed profile drops or changes the address that currently has a verified badge
- **THEN** verification becomes unavailable while the historical association remains available for explicit recheck
- **AND** a key lookup cannot establish or restore a badge, change the pinned key or follow a new address

#### Scenario: Domain changes the key

- **WHEN** an address recheck confirms reassignment
- **THEN** the TUI warns the user, removes the badge and identifies the original contact and pinned account without querying or adding the replacement
- **AND** the association remains absent after restart and the original account, grants and live conversation stay intact
