# Spec Delta

## MODIFIED Requirements

### Requirement: Interactive publication consent

Only the primary SHALL be able to prepare, approve, refresh or stop publication. Before approval the TUI SHALL show the npub, exact selected destinations and retry choice per selected event, any proposed public name fields and any selected device list's active and withdrawn counts, revision and expiry. It SHALL explain that a published roster links current and withdrawn device identifiers to the account and disabling sends cannot erase retained copies.

#### Scenario: Owner review

- **WHEN** the owner requests publication from setup or Profile with configured eligible destinations
- **THEN** review offers those targets without requiring URL entry and defaults to no retries and neither event selected
- **AND** only explicit confirmation of the reviewed events, destinations and retry choices permits dispatch, independently of local naming, sharing and search

#### Scenario: No valid decision

- **WHEN** no destination is eligible, the review is cancelled, a linked device attempts an owner action or role, event, eligibility, selection, freshness or retry choice changes before approval
- **THEN** no new publication is authorised and the client explains any refusal

#### Scenario: Refresh and stop

- **WHEN** a device publication enters its final day or expires
- **THEN** Profile distinguishes renewal due and expired, preserves existing grants and requires fresh review for Refresh publication
- **AND** stopping either publication cancels its pending work durably without claiming remote removal or preventing independent search

#### Scenario: Incomplete preparation

- **WHEN** one selected event cannot be prepared
- **THEN** neither event is approved or sent by the request and a subset requires a new explicit choice and review

## ADDED Requirements

### Requirement: Safe public name replacement

The primary SHALL compare retained signed profile history with bounded kind 0 results from disclosed search and selected name publication relays before signing a TUI update. The client SHALL verify author, signature, event ID, creation time and matching completion of the latest result, disclose incomplete coverage and preserve unrelated fields and tags.

#### Scenario: New name

- **WHEN** no profile is known and all selected sources return complete empty responses from at least two distinct destinations
- **THEN** the owner can review a new profile with the chosen public text in name and display_name
- **AND** a lone empty source cannot authorise a minimal replacement

#### Scenario: Editing a profile

- **WHEN** the latest valid profile is confirmed by a complete query and another source is unavailable without stronger evidence
- **THEN** the review identifies the unavailable source and the previous and proposed display name, preserves any existing handle and fills a missing handle from the draft
- **AND** the replacement has a strictly later timestamp even for edits in the same second and retains nip05, biography, pictures, extensions and tags

#### Scenario: Uncertain replacement

- **WHEN** the latest profile is conflicting, malformed, future dated or lacks a complete winning query
- **THEN** the client refuses replacement without falling back to an older or minimal document

#### Scenario: Recover an unconfirmed profile

- **WHEN** all sources complete without confirming the currently approved event and supply no conflicting or newer evidence
- **THEN** the owner can explicitly review and approve the identical retained signed bytes for the same public name
- **AND** changing the name still requires a complete winning query

#### Scenario: Superseded by unsafe content

- **WHEN** a signed successor or competing profile contains possible key material during CLI or interactive publication
- **THEN** the client cancels pending name sends and withdraws obsolete approval durably without saving the unsafe body
- **AND** a cached profile alone cannot authorise replay after restart or withdrawal

#### Scenario: CLI interoperability

- **WHEN** the explicit single-relay NIP-05 command encounters a known profile
- **THEN** missing or different nip05 still blocks named publication and an empty relay cannot cause loss of locally known metadata
- **AND** if the local profile contains other fields or tags, an empty relay requires interactive review and receives no event from this command
- **AND** a later interactive rename retains any NIP-05 value published by the command
- **AND** a valid short local name with a secret-like prefix is allowed only as the top-level NIP-05 address, independently of JSON formatting

### Requirement: Independent publication dispatch

The application SHALL retain the exact approved kind 0 and kind 32187 events with independent destinations, outcomes, retry choices and stop controls. Only devices SHALL use the seven-day import window. A matching positive acknowledgement SHALL establish receipt at that destination alone.

#### Scenario: Independent results

- **WHEN** the same relay accepts only one of the two kinds
- **THEN** the client identifies which event succeeded and which failed without claiming search visibility
- **AND** only eligible transient failures resume with remaining budget after restart using the identical approved bytes regardless of private draft changes

#### Scenario: Lost consent

- **WHEN** one event is superseded or stopped or an approved target is removed
- **THEN** affected work stops across restart, late acknowledgements cannot confirm another attempt and all unaffected approvals remain independent
