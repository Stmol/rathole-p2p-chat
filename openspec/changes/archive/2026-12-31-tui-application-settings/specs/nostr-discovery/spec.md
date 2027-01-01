## ADDED Requirements

### Requirement: Current destinations during live edits

A change to relevant relay preferences SHALL invalidate affected search, refresh, sharing and publication reviews before further action. The next preview SHALL reflect the current verified policy. If policy cannot be verified, the session SHALL suspend affected actions with a visible explanation.

#### Scenario: Changed selection during work

- **WHEN** a configured search destination changes during lookup or a relevant relay changes during hint checking or publication review
- **THEN** obsolete work stops and a late result or old confirmation cannot reopen review, change a binding, grant access, send, approve or copy
- **AND** restoring identical preferences still requires fresh review and no replacement destination is contacted automatically

#### Scenario: Independent search and publishing

- **WHEN** a user enables search for A and publication eligibility for B
- **THEN** the next configured search preview includes A and excludes B if search is off there
- **AND** B becomes available for primary publication review without gaining approval, retries or automatic inclusion in a shared profile
- **AND** changing only search does not revoke existing authorised publication

### Requirement: Consent withdrawal across settings failures

Disabling publication eligibility or removing a destination SHALL withdraw its authorisation durably before saving the changed policy. The client SHALL disclose any withdrawal separately from the settings outcome. Neither rollback nor later eligibility SHALL restore withdrawn consent.

#### Scenario: Removal during a submission

- **WHEN** a selected target is disabled while a submission or retry is pending
- **THEN** the client cancels affected work, prevents further sends to that target across restart and never attributes late receipts to new work
- **AND** it makes no claim to retract transmitted data and retains independent decisions for still authorised destinations

#### Scenario: File write fails after withdrawal

- **WHEN** withdrawal succeeds but the settings file cannot be replaced
- **THEN** the TUI shows the unchanged preference and explains that fresh approval is required
- **AND** no retry resumes for the withdrawn target after restart, re-enabling or re-adding it

#### Scenario: Withdrawal cannot be verified

- **WHEN** the client cannot establish the durable outcome of a required withdrawal
- **THEN** it refuses the settings replacement, stops affected publication and reports the need for recovery without claiming success
