## ADDED Requirements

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

Contacts SHALL offer local rename, alias clearing and confirmed whole-contact removal. Verified friend details SHALL provide the full account key, Copy Nostr ID, verification status, device count, connection state and refresh controls without exposing raw transport identifiers.

#### Scenario: Label and details

- **WHEN** a user sets or clears an alias
- **THEN** the list and details prefer the saved alias, then currently verified address, then shortened npub or a stable generic device-only label, preserving unread counts separately
- **AND** remote text cannot act as a trusted label or terminal command, Connected indicates only a local handshake and copying a friend writes only that friend's bare canonical npub

#### Scenario: Remove friend

- **WHEN** the user confirms removal of a friend with connected and reconnecting devices
- **THEN** every grant retires immediately under Contact revocation, the address binding clears and the friend leaves the active list without affecting unrelated chats
- **AND** cancelling before confirmation leaves the friend and all permissions unchanged
