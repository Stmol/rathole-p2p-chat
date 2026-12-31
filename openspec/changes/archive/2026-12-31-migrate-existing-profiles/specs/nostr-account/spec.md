# Spec Delta

## MODIFIED Requirements

### Requirement: Account continuity

The client SHALL verify the active account and local endpoint against the legacy marker before adoption and the database pin and role after adoption. It SHALL preserve canonical owner pins and verify pending consent and linked authorisation against the actual local device. It SHALL reject missing credentials, corrupt pins and inconsistent evidence without automatic replacement.

#### Scenario: Lost or changed credential

- **WHEN** a pin exists and the device key is missing, the owner profile's account key is missing or the active identity disagrees with the pin
- **THEN** startup fails before creating a replacement or changing the pin

#### Scenario: Corrupt marker

- **WHEN** the stored identifier, pending request or linked authorisation is truncated, malformed or noncanonical
- **THEN** startup reports a verification error without disclosing its contents

#### Scenario: Interrupted initialisation

- **WHEN** the account secret was saved during initial creation but no pin was installed and there is no conflicting signed history or evidence of prior adoption
- **THEN** the next launch establishes the pin from the same credential and device

#### Scenario: Missing marker with residual authority

- **WHEN** account.npub is missing before adoption but friends.json or roster.json exists
- **THEN** startup refuses to initialise a replacement identity or inherit those permissions

#### Scenario: Pending consent survives migration

- **WHEN** a pending profile is migrated
- **THEN** a repeat request for the same owner and device returns the identical signed consent
- **AND** ordinary bootstrap and signing remain blocked until a valid link completes

#### Scenario: Linked account survives migration

- **WHEN** a linked secondary with local contact decisions is migrated
- **THEN** it retains its owner pin and secondary authorisation without using a local account signer
- **AND** it preserves local permissions and rejects an invalid or stale replacement roster
