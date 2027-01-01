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

### Requirement: Friends in the running session

Each successful approval, conversion or update SHALL reconcile local permissions and the running chat from the verified committed state without restart. A contact SHALL have one conversation across all approved devices.

#### Scenario: Convert in place

- **WHEN** a user confirms Link for a device-only contact with an active conversation
- **THEN** the contact keeps its identity, alias, selection, draft, transcript, pending submissions and unread count and gains only the reviewed signed grants
- **AND** the former independent grant cannot admit traffic or survive a later accepted withdrawal

#### Scenario: Add or repeat

- **WHEN** the user adds a friend and repeats the identical active approval
- **THEN** the friend appears immediately once, with an already-added notice on repeat and no duplicate sessions or restored removals
- **AND** self-approval and conflicting ownership produce distinct actionable refusals

#### Scenario: Uncertain result

- **WHEN** a contact write fails
- **THEN** the application reports the failure and reconciles the actual verified outcome before reporting success or allowing new access
- **AND** a verified rollback leaves prior permissions intact and an unverifiable outcome stops admission

### Requirement: Contact controls

Contacts SHALL offer local rename, alias clearing and confirmed whole-contact removal. Verified friend details SHALL provide the full account key, Copy Nostr ID, public name when available, verification status, device count, connection state and refresh controls without exposing raw transport identifiers. All TUI references to an active contact SHALL use the same label priority, including notifications and confirmations.

#### Scenario: Label and details

- **WHEN** a user sets or clears an alias
- **THEN** the list, conversation, details, contact notifications and confirmations prefer the saved alias, then public display_name, public name, currently verified address and finally shortened npub, preserving unread counts separately
- **AND** an independent device without an alias displays Contact N with its stable local number
- **AND** remote text cannot act as a trusted label or terminal command, Connected indicates only a local handshake and copying a friend writes only that friend's bare canonical npub

#### Scenario: Remove friend

- **WHEN** the user confirms removal of a friend with connected and reconnecting devices
- **THEN** every grant retires immediately under Contact revocation, the address binding clears and the friend leaves the active list without affecting unrelated chats
- **AND** cancelling before confirmation leaves the friend and all permissions unchanged

#### Scenario: Contact notices and confirmation targets

- **WHEN** a check reports a warning, an address is reassigned or the user reviews a contact action
- **THEN** the displayed label identifies the affected contact independently of the current selection and preserves the stable number where required
- **AND** a rename, changed selection or removal cannot redirect a pending action or attribute an earlier result to another contact

#### Scenario: Public name and address

- **WHEN** a signed public name resembles an address or a local alias hides the public name
- **THEN** approval review and friend details identify the public name separately from address verification
- **AND** only a currently verified address may receive a verified badge

#### Scenario: Duplicate labels

- **WHEN** two different friend accounts have the same visible name, including after fitting to a compact view
- **THEN** their labels include distinguishing key suffixes that remain distinguishable in compact views and their full keys remain available in details
- **AND** resizing keeps the complete canonical npub accessible through keyboard navigation and wrapping or scrolling, with a resize prompt if verification cannot fit

#### Scenario: Unsafe remote text

- **WHEN** a public label is blank, exceeds 128 UTF-8 bytes or contains control characters, line separators or misleading bidirectional formatting
- **THEN** the client rejects the unsafe label before rendering, without echoing it in errors or altering any local alias
