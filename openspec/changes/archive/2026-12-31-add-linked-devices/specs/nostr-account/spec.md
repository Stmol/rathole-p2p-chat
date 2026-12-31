# Spec Delta

## MODIFIED Requirements

### Requirement: Account credential protection

An owner profile SHALL store an independent account secret only in the OS keychain or derive a distinct development account key from the existing development secret without another secret file. A linked profile SHALL verify its public authorisation and use only its local device credential for transport, without requiring the owner's account secret.

#### Scenario: Secure storage fails

- **WHEN** the keychain refuses account access
- **THEN** startup fails with the operation and no secret in diagnostics, without falling back to a file

#### Scenario: Development restart

- **WHEN** development launches twice with the same device key
- **THEN** both runs return the same account and the only plaintext secret file remains device.key

#### Scenario: Linked startup

- **WHEN** a linked profile restarts with a valid signed authorisation for its stored device
- **THEN** the active account is the signing owner's npub without loading a local account signer

### Requirement: Account continuity

The client SHALL verify the active account against its persisted public marker before use. It SHALL preserve canonical owner pins, verify signed linked markers against the actual local endpoint and reject missing credentials, corrupt markers and inconsistent retained account data without automatic replacement.

#### Scenario: Lost or changed credential

- **WHEN** a marker exists and the device key is missing, the owner profile's account key is missing or the active identity disagrees with the marker
- **THEN** startup fails before creating a replacement or changing the marker

#### Scenario: Corrupt marker

- **WHEN** the stored identifier or linked authorisation is truncated, malformed or noncanonical
- **THEN** startup reports a marker error without disclosing its contents

#### Scenario: Interrupted initialisation

- **WHEN** the account secret was saved but the marker was never installed and no signed contact history or owner roster exists
- **THEN** the next launch restores the marker from the same credential

#### Scenario: Missing marker with residual authority

- **WHEN** account.npub is missing but friends.json or roster.json exists
- **THEN** startup refuses to initialise a replacement identity or inherit those permissions
