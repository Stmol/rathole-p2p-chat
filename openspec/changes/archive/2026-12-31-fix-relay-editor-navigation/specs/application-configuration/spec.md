# Spec Delta

## ADDED Requirements

### Requirement: Context-sensitive relay shortcuts

The TUI SHALL align relay hints and keyboard actions with the active tab and selected row while preserving global commands, modal input and chat insert mode.

#### Scenario: Relays is active in normal mode

- **WHEN** the Relays tab is selected with any panel focused and no overlay open in normal mode
- **THEN** compact and full hints include `n Nostr` when hints are displayed, and `n` opens discovery settings when editing is available
- **AND** contact actions such as `d` for friend details and `f` for adding a friend are neither advertised nor triggered
- **AND** switching back to Contacts restores its shortcuts

#### Scenario: Nostr removal depends on the selected row

- **WHEN** the user navigates Nostr discovery preferences
- **THEN** the editor offers `r Remove` and accepts a removal review only for a selected user relay
- **AND** built-in rows and an empty list offer no removal action

### Requirement: Relay editor continuity

After Apply the TUI SHALL restore the originating Iroh menu or Nostr discovery list from confirmed settings. A subsequent edit SHALL use the current revision and require a fresh review.

#### Scenario: Consecutive edits

- **WHEN** the application confirms a mode or relay change
- **THEN** the same editor remains available with the updated state and the same row selected if it survives
- **AND** the user can review another edit without reopening the editor

#### Scenario: Removing a selected row

- **WHEN** removal succeeds in either section
- **THEN** selection moves to the next row or the preceding row if the removed row was last
- **AND** an empty list keeps Add available with no row selected

#### Scenario: Unsuccessful edit or warning

- **WHEN** Apply reports a refusal, rollback, warning or edit block
- **THEN** the outcome and any recovery guidance remain visible without presenting an unconfirmed edit as applied
- **AND** returning to the editor cannot bypass an edit block or reuse an obsolete review
