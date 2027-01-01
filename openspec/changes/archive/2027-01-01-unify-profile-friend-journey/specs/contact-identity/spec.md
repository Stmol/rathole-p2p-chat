# Spec Delta

## MODIFIED Requirements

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
