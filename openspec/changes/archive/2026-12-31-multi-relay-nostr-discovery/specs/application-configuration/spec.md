## MODIFIED Requirements

### Requirement: Complete transport policy

The client SHALL write complete TOML v2 with integer version, string `network.mode` (`auto`, `relay-only`, `direct-only`), unsigned byte `network.iroh.built_in_version`, array `network.iroh.relays` and the required Nostr policy. Each Iroh row SHALL contain only a public string `url`, `source` (`built_in` or `user`) and boolean `enabled`. Only strict integer version 1 omits Nostr. Reject unknown, duplicate, missing or invalid fields at every level.

#### Scenario: Invalid document despite an override

- **WHEN** a mode override exists and the file is truncated, unsupported, unreadable or has invalid settings
- **THEN** inspection and startup report the failing path and safe error details without rewriting the file or falling back to defaults or legacy data

#### Scenario: A disabled row contains invalid data

- **WHEN** an Iroh row repeats a parsed relay URL or contains a URL without a host, with unsupported scheme, credentials, query, fragment or control characters, even when disabled
- **THEN** the client rejects the document and identifies the row without exposing rejected text in diagnostics or terminal output

## ADDED Requirements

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
