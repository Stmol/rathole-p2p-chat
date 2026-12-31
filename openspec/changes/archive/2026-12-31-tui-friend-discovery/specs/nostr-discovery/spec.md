## ADDED Requirements

### Requirement: Interactive friend search

Add friend SHALL accept a public npub, nprofile or NIP-05 address and preview destinations before search. Search SHALL grant no access, initiate no publication and remain independent of live chat.

#### Scenario: Destination consent

- **WHEN** a user prepares a search
- **THEN** the TUI explains which operators learn the public key and which domain receives the local name, with configured search relays ready without manual URL entry
- **AND** extra hints start unchecked, require per-request consent before DNS or contact, and never become saved preferences
- **AND** an empty selection cannot silently enable any destination

#### Scenario: Unsafe input

- **WHEN** the user types or pastes secret material or malformed input
- **THEN** the TUI rejects it without disclosing secrets on screen, in diagnostic output or over the network

#### Scenario: Bounded search

- **WHEN** sources finish or the common deadline expires
- **THEN** the TUI reports source outcomes and distinguishes no record, expired publication, unavailable relays, incomplete evidence, conflicting records and invalid signatures
- **AND** only a result eligible under Concurrent search and evidence can open review, with partial coverage disclosed

#### Scenario: Cancel or replace

- **WHEN** a user dismisses review, cancels a slow request, replaces its input or changes search policy
- **THEN** obsolete work stops and late results cannot reopen review, change a binding or grant permission
- **AND** existing chat processes input, incoming text, sends and receipts during search and outages

### Requirement: Interactive refresh

Users SHALL be able to refresh devices by pinned key independently of address availability and recheck a bound address. Refresh SHALL expose pending changes without applying any change to permissions automatically.

#### Scenario: Pending devices

- **WHEN** a refresh finds a new device or a withdrawal
- **THEN** the TUI offers the differences for explicit account approval and communicates that the current local grants remain until the user applies the update or removes access

#### Scenario: Verification interrupted

- **WHEN** a stored address lacks a current verification after restart or rechecking times out
- **THEN** the association remains with Verification unavailable and no verified badge until the same mapping and signed latest profile are verified again

#### Scenario: Domain changes the key

- **WHEN** an address recheck confirms reassignment
- **THEN** the TUI warns the user, removes the badge and shows the original alias or pinned key without querying or adding the replacement
- **AND** the association remains absent after restart and the original account, grants and live conversation stay intact
