# nostr-account Specification

## Purpose

Give a local profile a stable Nostr account and let users distinguish it from the device used for Iroh chat.

## Requirements

### Requirement: Automatic local account creation

The TUI and `rathole account` SHALL initialise a single local Nostr account per profile on first use and reuse it across launches without requiring a network service or publishing any identity.

#### Scenario: Upgrade with a device and contacts

- **WHEN** an existing device starts the TUI for the first time after upgrade
- **THEN** the client creates its account without changing the Iroh peer ID, existing contacts or chat permissions

#### Scenario: Concurrent first use

- **WHEN** two processes initialise a new profile concurrently
- **THEN** both successful starts identify the same account and device and subsequent starts reuse them

#### Scenario: Unrelated commands

- **WHEN** help, version or an existing placeholder command runs
- **THEN** no account is created

### Requirement: Account credential protection

The normal profile SHALL generate an independent account secret and store it only in a dedicated OS keychain entry. Development SHALL derive a distinct key from the existing development secret without accessing the keychain or persisting another secret.

#### Scenario: Secure storage fails

- **WHEN** the keychain refuses account access
- **THEN** startup fails with the operation and no secret in diagnostics, without falling back to a file

#### Scenario: Development restart

- **WHEN** development launches twice with the same device key
- **THEN** both runs return the same account and the only plaintext secret file remains device.key

### Requirement: Account continuity

The client SHALL verify the account against its persisted public identifier before use and reject corrupt markers, missing account credentials and mismatches without silently replacing them.

#### Scenario: Lost or changed credential

- **WHEN** a marker exists and the device key is missing, the account key is missing or the derived account public key differs
- **THEN** startup fails before creating a replacement or changing the marker

#### Scenario: Corrupt marker

- **WHEN** the stored identifier is truncated, malformed or noncanonical
- **THEN** startup reports a marker error without disclosing its contents

#### Scenario: Interrupted initialisation

- **WHEN** the account secret was saved but the marker was never installed
- **THEN** the next launch restores the marker from the same credential

### Requirement: Public identity display

The client SHALL expose the full lowercase NIP-19 npub separately from the Iroh peer ID without revealing secret material.

#### Scenario: Offline inspection

- **WHEN** the user runs `rathole account` successfully
- **THEN** stdout contains only the npub followed by a newline and neither chat nor the TUI starts

#### Scenario: TUI identification

- **WHEN** the user views their own identity in the TUI
- **THEN** they can read their account npub and distinguish it from the existing device ID
