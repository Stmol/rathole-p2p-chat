# Spec Delta

## ADDED Requirements

### Requirement: Guided Add friend journey

In Contacts, f SHALL open or resume one Add friend flow. One masked field SHALL accept every Interactive friend search input. The preview SHALL identify the detected method and recipients before disclosure. The TUI SHALL explain how to continue without a name index or private alias.

#### Scenario: Method before dispatch

- **WHEN** a user submits a public name, NIP-05 address, npub or nprofile
- **THEN** the offline preview distinguishes text search, domain verification and direct account lookup, including which public identifier format was supplied
- **AND** it distinguishes configured recipients from any optional choices and shows what each receives without treating an index or hint as prior consent

#### Scenario: No useful name matches

- **WHEN** no index can be selected, selected sources lack text search, a query fails or the selected indexes return no matching profile
- **THEN** the TUI explains the observed outcome and how to ask for a trusted Nostr ID or address and use it in the same field
- **AND** it makes no claim that the person or profile is absent elsewhere, performs no automatic fallback and keeps direct lookup subject to its own destination review

#### Scenario: Profile without devices

- **WHEN** the selected account has no usable device list
- **THEN** the TUI distinguishes the public profile from the separately required Rathole device list and explains the relevant next step for missing destinations, missing records or expiry
- **AND** an index hit alone never enables approval

#### Scenario: Approval without an alias

- **WHEN** a user reviews a new friend on a regular or narrow terminal
- **THEN** review explains that a private alias is optional and available later from Friend details, without adding a required edit
- **AND** approval preserves Independent candidate verification, including access to the full npub and separate key comparison and device confirmation when required
- **AND** cancellation leaves the conversation and draft available without granting access

## MODIFIED Requirements

### Requirement: Interactive publication consent

Only the primary SHALL be able to prepare, approve, refresh or stop publication. Before approval the TUI SHALL show the npub, exact selected destinations and retry choice per selected event, any proposed public name fields and any selected device list's active and withdrawn counts, revision and expiry. It SHALL explain that a published roster links current and withdrawn device identifiers to the account and disabling sends cannot erase retained copies.

#### Scenario: Owner review

- **WHEN** the owner requests publication from setup or Profile with configured eligible destinations
- **THEN** the same Publish profile flow offers those targets without requiring URL entry and defaults to no retries and neither event nor its recipients selected
- **AND** only explicit confirmation of the reviewed events, destinations and retry choices permits dispatch, independently of local naming, sharing and search

#### Scenario: Choosing a route

- **WHEN** the owner decides where to publish
- **THEN** the TUI explains how to make a chosen relay eligible in Nostr settings, choose an index that accepts public profiles for the name and select device recipients separately for lookup by key
- **AND** it explains that receipt cannot guarantee indexing, replication or reachability and offers sharing the Nostr ID as a way to bypass name search
- **AND** the guidance never adds, probes, selects or authorises a destination

#### Scenario: No valid decision

- **WHEN** no destination is eligible, the review is cancelled, a linked device attempts an owner action or role, event, eligibility, selection, freshness or retry choice changes before approval
- **THEN** no new publication is authorised and the client explains any refusal

#### Scenario: Refresh and stop

- **WHEN** a device publication enters its final day or expires
- **THEN** Profile distinguishes renewal due and expired, preserves existing grants and directs the owner to Publish profile for fresh review
- **AND** stopping either publication cancels its pending work durably without claiming remote removal or preventing independent search

#### Scenario: Mixed results

- **WHEN** only the name or only the device list receives confirmations, or only some recipients confirm
- **THEN** Profile identifies each item's coverage, relay results, any scheduled retry and corresponding stop control under Publication during chat
- **AND** the same Publish profile action remains the route for a fresh decision on either item without silently reauthorising the other
- **AND** leaving a review grants no new consent and closing Profile does not itself stop previously authorised work

#### Scenario: Superseded local name publication

- **WHEN** a friend lookup of the owner's account withdraws an approved name publication based on newer or unsafe signed evidence
- **THEN** Profile reflects the committed withdrawal including the absence of a stale stop control, even when the lookup reports a failure
- **AND** the separate device publication and unrelated approvals remain unchanged

#### Scenario: Incomplete preparation

- **WHEN** one selected event cannot be prepared
- **THEN** neither event is approved or sent by the request and a subset requires a new explicit choice and review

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

#### Scenario: All approved destinations withdrawn

- **WHEN** the owner disables publication to every previously approved name destination and later enables a relay
- **THEN** retained event bytes and disabled targets alone cannot permit replay, including after restart
- **AND** replacement requires a fresh complete winning query and explicit approval under Safe public name replacement
