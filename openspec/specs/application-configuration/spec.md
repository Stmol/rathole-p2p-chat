# application-configuration Specification

## Purpose

Give each local profile a predictable Iroh transport policy across inspection, live edits and restarts.

## Requirements

### Requirement: Profile-specific settings

The client SHALL resolve the documented storage profile before settings. The normal profile SHALL use the platform Rathole configuration directory and development SHALL use `~/.config/rathole/dev` for `config.toml`. Settings SHALL NOT select storage, relocate files or contain secrets.

#### Scenario: Linux profiles share a home

- **WHEN** a developer starts both profiles with the default XDG paths
- **THEN** normal settings use `~/.config/rathole/config.toml` and development settings use `~/.config/rathole/dev/config.toml`
- **AND** neither profile changes the other's preferences or the existing credential locations

#### Scenario: Storage override in TOML

- **WHEN** the document contains a storage profile or key field
- **THEN** the client rejects the document without echoing the field value or changing the secret backend

### Requirement: Complete transport policy

The client SHALL write complete TOML v2 with integer version, string `network.mode` (`auto`, `relay-only`, `direct-only`), unsigned byte `network.iroh.built_in_version`, array `network.iroh.relays` and the required Nostr policy. Each Iroh row SHALL contain only a public string `url`, `source` (`built_in` or `user`) and boolean `enabled`. Only strict integer version 1 omits Nostr. Reject unknown, duplicate, missing or invalid fields at every level.

#### Scenario: Invalid document despite an override

- **WHEN** a mode override exists and the file is truncated, unsupported, unreadable or has invalid settings
- **THEN** inspection and startup report the failing path and safe error details without rewriting the file or falling back to defaults or legacy data

#### Scenario: A disabled row contains invalid data

- **WHEN** an Iroh row repeats a parsed relay URL or contains a URL without a host, with unsupported scheme, credentials, query, fragment or control characters, even when disabled
- **THEN** the client rejects the document and identifies the row without exposing rejected text in diagnostics or terminal output

### Requirement: First use and legacy relay adoption

Only a profile without settings or previous adoption evidence SHALL start with `auto` and the shipped relay set. If only legacy settings exist, the client SHALL accept only a strict `relays.toml` v2, preserve its full relay policy and use `auto` as the unsaved mode default. Mutating startup SHALL establish the new authority before transport starts. It SHALL NOT update legacy settings.

#### Scenario: First launch

- **WHEN** the TUI initializes a fresh profile under the exclusive profile lock
- **THEN** it stores the shipped revision and relay rows once with the default mode regardless of environment overrides

#### Scenario: User policy survives conversion

- **WHEN** legacy settings contain disabled built-ins, a custom relay or an empty array
- **THEN** conversion preserves the exact revision, row order, URLs, origins and flags, including an explicitly empty array
- **AND** subsequent launches with a changed shipped set never merge in additional rows

#### Scenario: Legacy validation fails

- **WHEN** the only settings file declares a different legacy version or lacks a required field
- **THEN** startup and inspection fail visibly and leave both paths untouched

#### Scenario: Damaged initialization evidence

- **WHEN** the data directory contains an unreadable `config.initialized` or its contents differ from the single ASCII byte `1`
- **THEN** inspection and startup report the error even if `config.toml` is valid
- **AND** inspection remains read-only
- **AND** startup leaves `config.toml`, `relays.toml` and `config.initialized` untouched

#### Scenario: Interrupted or lost settings

- **WHEN** a complete new document and an older relay file coexist after interruption
- **THEN** the new document alone determines policy
- **AND** once adoption is recorded, losing the new document causes an explicit recovery error even when old relay settings remain

### Requirement: One effective startup policy

Inspection and chat startup SHALL resolve the same validated policy using explicit CLI options where applicable, documented environment overrides, saved preferences and defaults in descending order. Only `RATHOLE_IROH_PATH_MODE` overrides saved mode at launch. An invalid override SHALL fail visibly. Inspection SHALL be read-only and report configuration without claiming reachability.

#### Scenario: Preview before conversion

- **WHEN** the user runs `rathole relays` with a valid temporary mode and only legacy settings
- **THEN** it reports the override and all legacy relay states without seeding files, acquiring credentials or starting transport

#### Scenario: No enabled relay

- **WHEN** an empty or fully disabled policy resolves to auto or relay-only
- **THEN** inspection shows that policy and startup refuses to bind with instructions to enable a relay or explicitly select direct-only
- **AND** direct-only can start with the unchanged list without enabling a relay

### Requirement: Scope of relay settings

The Relays tab and read-only `rathole relays` output SHALL explain that enabled rows determine which home relay this device can choose. Both SHALL explain that direct-only disables chat relaying without guaranteeing LAN isolation. Neither SHALL infer actual traffic from these settings.

#### Scenario: A peer uses a locally disabled relay

- **WHEN** Alice disables relay X, keeps another relay enabled in auto mode and inspects either view
- **THEN** the view shows X as disabled and explains that the client may still contact a disabled relay to reach a peer who uses it as their home relay

### Requirement: Existing Relays tab edits

The client SHALL save successful relay edits and, without a launch override, mode changes. With a mode override, subsequent mode selections SHALL be visibly session-only. Before selection the client SHALL disclose whether direct-only LAN announcements will recur at restart. Relay edits SHALL preserve the saved mode and built-in revision. No edit SHALL leave a running relay-using mode without an enabled relay.

#### Scenario: Persistent mode

- **WHEN** the user successfully switches to direct-only without an override and disables the last relay
- **THEN** restarting without overrides restores direct-only with all relays disabled

#### Scenario: Temporary testing

- **WHEN** a user launches with a mode override, changes mode and adds a relay
- **THEN** the next unoverridden launch uses the previous saved mode and the edited list

#### Scenario: A temporary mode masks a saved relay requirement

- **WHEN** direct-only is temporary and the saved mode is auto or relay-only
- **THEN** disabling the last enabled relay is refused before writing or rebuilding, with guidance to persist direct-only first

#### Scenario: Recovery from an already disabled legacy set

- **WHEN** the user starts explicitly with `RATHOLE_IROH_PATH_MODE=direct-only` and enables or adds a relay
- **THEN** the saved auto policy becomes usable at the next ordinary launch without enabling any other relay

#### Scenario: Invalid live selection

- **WHEN** the user selects a relay-using mode with no enabled relay or tries to disable the last relay in such a mode
- **THEN** the application explains the conflict without saving or rebuilding

### Requirement: Consistent settings replacement

The client SHALL serialize edits, atomically replace complete validated settings and distinguish failure before replacement from uncertain durability afterwards. A failed transport change SHALL preserve the prior live endpoint and attempt to restore the prior saved policy. The client SHALL report any divergence and prevent further edits until reconciled.

#### Scenario: Save fails before replacement

- **WHEN** validation, writing, syncing the candidate or replacement fails before visibility
- **THEN** the previous document and transport remain unchanged and the user sees the failed operation

#### Scenario: Directory sync fails

- **WHEN** the replacement becomes visible but syncing the directory fails
- **THEN** the application reports uncertain durability and reconciles the running policy with the visible settings or stops with a recovery error

#### Scenario: Endpoint binding fails

- **WHEN** binding fails after a saved edit
- **THEN** the old endpoint remains active and a successful rollback restores all previous settings
- **AND** a rollback failure identifies both errors and blocks further edits until recovery

#### Scenario: Previous endpoint shutdown fails

- **WHEN** a replacement is already active and closing the old endpoint fails
- **THEN** the client retains and displays the applied policy and reports the cleanup error separately

### Requirement: Independent discovery policy

TOML v2 SHALL require `network.nostr.built_in_version` as an unsigned byte and `network.nostr.relays` as an ordered array of unique rows containing only a credential-free root relay URL `url`, `source` (`built_in` or `user`), boolean `search` and boolean `publish`. Publication eligibility SHALL grant neither consent nor permission to share URLs. No Nostr edit SHALL change Iroh settings or restart chat.

#### Scenario: Existing preferences

- **WHEN** read-only inspection or locked startup encounters a valid v1 config
- **THEN** both preserve the full saved Iroh policy and supply the same initial Nostr preferences with publication disabled until separate consent, even for an eligible relay
- **AND** only mutating startup saves the verified atomic upgrade and no v2 load merges new defaults

#### Scenario: Empty or disabled discovery

- **WHEN** a user disables all searches or removes all discovery relays
- **THEN** no implicit fallback relay receives a search and valid Iroh chat can still start
- **AND** explicit CLI relay selection remains independent

#### Scenario: Invalid discovery settings

- **WHEN** even a disabled Nostr row contains credentials, non-root routing data, a duplicate destination or an invalid transport
- **THEN** loading fails with a safe field location without echoing the submitted URL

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

### Requirement: Trace filter environment encoding

The application SHALL use the default trace filter only when RATHOLE_TRACE_FILTER is absent and reject non-Unicode values at startup.

#### Scenario: Invalid encoding
- **WHEN** the supplied filter cannot be represented as Unicode
- **THEN** startup returns InvalidInput naming the variable without printing its value

### Requirement: Trusted Unix settings

Settings reads SHALL reject foreign ownership and group or other write access on the settings directory or file and verify the opened file identity.

#### Scenario: Writable configuration
- **WHEN** a settings file or its directory allows group writes on Unix
- **THEN** inspection and adoption reject it before applying the policy
