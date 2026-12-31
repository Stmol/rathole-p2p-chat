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
