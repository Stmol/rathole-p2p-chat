## ADDED Requirements

### Requirement: Network settings in the Relays tab

The TUI SHALL offer distinct Iroh chat and Nostr discovery sections with keyboard access to row origin, destination and applicable controls. Each section SHALL support adding user relays, disabling and re-enabling built-in or user rows and removing user rows. The TUI SHALL keep policy separate from actual connection and publication status.

#### Scenario: Temporary transport mode

- **WHEN** a user opens Iroh settings under a launch override and changes mode
- **THEN** the view identifies the override, current session mode, saved mode and effect of restarting without the override
- **AND** before selecting a mode the user can read the home relay limits and direct-only LAN disclosure even at narrow widths or must resize before confirming

#### Scenario: Independent discovery flags

- **WHEN** a user adds a Nostr relay
- **THEN** search and publication eligibility start unchecked and the user can select either, both or neither
- **AND** the view explains query disclosure, separate primary approval, retained copies and independent hint sharing before confirmation

#### Scenario: No implicit destinations

- **WHEN** the user disables the last search destination and restarts
- **THEN** the TUI explains how to enable search and shows the saved rows without adding defaults or promoting hints
- **AND** opening settings or saving discovery preferences initiates no lookup, probe or publication

### Requirement: Safe relay editing

The editor SHALL mask unvalidated typed and pasted URLs and reject invalid entries before saving or connecting. It SHALL keep rejected text and sensitive URL parts out of display, status, clipboard and diagnostics. Cancellation SHALL discard the draft without changing policy or consent.

#### Scenario: Invalid relay

- **WHEN** a user submits credentials, a query, fragment, terminal control, routed Nostr URL, duplicate destination or a ninth Nostr row including disabled entries
- **THEN** the editor identifies the section and reason safely and leaves the settings and running networks untouched

#### Scenario: Ambiguous display

- **WHEN** two saved Iroh destinations share an origin but differ by path
- **THEN** the editor distinguishes the rows without exposing paths and applies an action only to the reviewed row

### Requirement: Coherent live edits

Each edit SHALL apply only against the reviewed settings state. The user SHALL see confirmed outcomes across both sections and a shared edit block when settings diverge.

#### Scenario: Interleaved changes

- **WHEN** a saved Nostr change is followed by an Iroh edit that fails to bind and rolls back successfully
- **THEN** the prior endpoint remains active and the latest Nostr policy survives in both sections and after restart
- **AND** a subsequent successful edit in either section preserves the other's saved state including any mode masked by an override

#### Scenario: Obsolete selection or external change

- **WHEN** an edit targets a replaced row or the file differs from the running snapshot
- **THEN** the client refuses the edit without overwriting newer choices
- **AND** file divergence or failed rollback blocks both editors with visible recovery guidance
