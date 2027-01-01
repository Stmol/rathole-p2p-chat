## ADDED Requirements

### Requirement: Profile clipboard actions

Copy Nostr ID and the default Share profile action SHALL copy only the canonical bare npub offline. Optional nprofile sharing SHALL require a separate selection and explicit confirmation of the exact full account key and ordered public relay hints for that copy.

#### Scenario: Mixed destinations

- **WHEN** a user selects one safe public hint alongside available private destinations and an unsafe token-bearing candidate is supplied
- **THEN** only the selected checked public URL appears in the export preview and decoding the confirmed clipboard value reproduces that preview exactly
- **AND** opening Share profile again defaults to bare npub regardless of earlier choices or relay preferences

#### Scenario: Cancelled, unsafe or failed copy

- **WHEN** selection changes, validation fails or review closes before approval
- **THEN** no stale or unsafe result writes the clipboard and any changed selection needs new review
- **AND** a clipboard write failure is reported without a success message or substitute output

### Requirement: Interactive publication consent

Only the primary SHALL be able to prepare, approve, refresh or stop publication. Before approval the TUI SHALL show the npub, active and withdrawn device counts, revision, expiry, exact eligible destinations and retry choice. It SHALL explain that publication links current and withdrawn device identifiers to the account and disabling sends cannot erase retained copies.

#### Scenario: Owner review

- **WHEN** the owner requests publication from setup or Profile with configured eligible destinations
- **THEN** review offers those targets without requiring URL entry and defaults to no retries
- **AND** only explicit confirmation of that signed roster, destinations and retry choice permits dispatch, independently of local naming, sharing and search

#### Scenario: No valid decision

- **WHEN** no destination is eligible, the review is cancelled, a linked device attempts an owner action or role, event, eligibility, selection, freshness or retry choice changes before approval
- **THEN** no new publication is authorised and the client explains any refusal

#### Scenario: Refresh and stop

- **WHEN** a publication enters its final day or expires
- **THEN** Profile distinguishes renewal due and expired, preserves existing grants and requires fresh review for Refresh publication
- **AND** stopping publication cancels pending work durably without claiming remote removal or preventing independent search

### Requirement: Publication during chat

The running TUI session SHALL drive authorised work independently of Profile visibility, display durable per-relay results and keep chat responsive during slow or unavailable discovery. Restart SHALL resume eligible retries automatically only within the approved scope and remaining budget.

#### Scenario: Partial success across restart

- **WHEN** A acknowledges the approved event, B has a transient failure and the user restarts with retries authorised
- **THEN** Profile shows partial coverage, each outcome and any next attempt, and only B resumes when due without reopening Profile
- **AND** zero confirmations remain unconfirmed, all targets confirmed means complete and no relay response establishes global visibility

#### Scenario: Ineligible work

- **WHEN** retries were declined, exhausted or stopped, a target is removed, authority is lost or a newer roster withdraws a device
- **THEN** no affected retry runs even after restart and delayed acknowledgements cannot update another event, attempt or destination
- **AND** startup, private invitations and membership changes create no new publication

#### Scenario: Background work

- **WHEN** a hint check or relay exchange stalls and the user returns to chat
- **THEN** existing permitted conversations continue processing input, incoming text, sends and receipts without waiting for discovery
- **AND** obsolete results cannot reopen a dismissed review or grant consent
