# Spec Delta

## ADDED Requirements

### Requirement: Private friend input classification

Add friend SHALL classify submitted input locally before any disclosure. Only safe, visible free text within the 128-byte public name limit SHALL qualify for name search. The client SHALL keep unclassified input masked, reject unsafe input without echo and never log or persist queries or candidate lists.

#### Scenario: Identifier or unsafe paste

- **WHEN** input contains secret prefixes in any case or position, raw 64-digit hexadecimal keys, transport IDs, malformed public identifiers, unsafe controls or misleading directional formatting
- **THEN** the client rejects it without displaying the value, including in errors, or sending any DNS, HTTP or relay request
- **AND** an invalid identifier never falls back to free text

#### Scenario: Identifier routing

- **WHEN** a user submits an npub, nprofile or address-like input
- **THEN** only the corresponding strict direct lookup can proceed after validation and destination consent
- **AND** typing, pasting and previewing alone cause no network requests

### Requirement: One-time profile index consent

The client SHALL offer configured search relays and the optional wss://relay.ditto.pub/ index for explicit selection on each name query. It SHALL disclose who receives the text and require confirmation of a nonempty selection before DNS or dispatch. The query SHALL grant no durable permission.

#### Scenario: Search by name

- **WHEN** the user submits a public name
- **THEN** index choices start unchecked and the preview identifies the text and exact destinations
- **AND** only confirmed operators receive a NIP-50 kind 0 search with limit 20, without disclosing any contact list or requesting devices

#### Scenario: Independent destinations

- **WHEN** a search is cancelled, fails or completes
- **THEN** settings, ordinary lookup destinations, publication, sharing and daily consent remain unchanged
- **AND** direct lookup remains available without the optional index or an implicit fallback

### Requirement: Bounded public name candidates

The client SHALL keep at most 20 distinct matching accounts in the result list, in memory only. Each match SHALL have a valid kind 0 author, event ID and signature, safe metadata and a unique non-future latest event confirmed by matching EOSE. The client SHALL compare the query locally as a Unicode case-insensitive substring of name or display_name after choosing the latest version.

#### Scenario: Namesakes and unrelated events

- **WHEN** several relays return two different accounts named Bob, repeated copies, mixed-case Cyrillic matches or biography-only hits
- **THEN** each matching account appears once with a public name and a distinguishing key fragment
- **AND** biography-only hits, unrelated names and unauthenticated events cannot supply candidates

#### Scenario: Stale or incomplete index

- **WHEN** a newer authenticated profile no longer matches, is invalid or lacks completion, or competing latest signed IDs exist
- **THEN** an older match cannot appear in its place
- **AND** a complete identical copy can confirm a valid interrupted result

#### Scenario: Coverage

- **WHEN** all selected relays respond or the common ten-second deadline expires
- **THEN** the client distinguishes explicit lack of search support, unavailability, incomplete or invalid responses and complete results with no local matches
- **AND** it discloses partial coverage and never presents failure as a complete empty result or relay-supplied errors as trusted text

### Requirement: Independent candidate verification

Selecting a name result SHALL initiate a separate destination review for a fresh lookup by author. The chosen key SHALL serve only as a filter. The client SHALL show the full npub and current findings before device approval and enforce independent comparison of a newly discovered key through the final access decision.

#### Scenario: Separate profile and device routes

- **WHEN** the user confirms the selected key and disclosed recipients
- **THEN** the client queries kind 0 and the Rathole roster for that key under the existing evidence, timing and cancellation rules
- **AND** only approved ordinary search relays receive roster requests and any additional approved index receives only the profile request
- **AND** a changed, missing or unconfirmed name is disclosed without presenting the index hit as current or verifying an address

#### Scenario: Unreachable account

- **WHEN** the chosen account has no usable signed Rathole roster on the approved relays
- **THEN** the client explains the lookup outcome and offers no device approval

#### Scenario: Two accounts named Bob

- **WHEN** the user selects one of two unfamiliar accounts named Bob or resolves a new NIP-05 address
- **THEN** approval stays disabled until independent comparison of the entire selected npub and requires separate explicit confirmation of the reviewed permissions
- **AND** a pinned-key confirmation or comparison with the other key fails even if the TUI is bypassed
- **AND** only an independently supplied trusted identifier or an already pinned account can use pinned confirmation

#### Scenario: Obsolete selection

- **WHEN** the request, selected account, permissions or relevant search policy changes or the user cancels
- **THEN** late results and stale selections or confirmations cannot resume the flow or alter access
- **AND** browsing alone never changes evidence, cached names, bindings or grants

## MODIFIED Requirements

### Requirement: Interactive friend search

Add friend SHALL accept a public npub, nprofile, NIP-05 address or public name and preview destinations before search. Search SHALL grant no access, initiate no publication and remain independent of live chat.

#### Scenario: Destination consent

- **WHEN** a user prepares a direct search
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
