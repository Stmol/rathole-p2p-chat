# Proposal

## Why

Owner bootstrap can return a usable identity despite a corrupt or unrelated signed roster. Closed output streams can hide completed local changes behind a panic, and relay validation rejects valid paths and queries containing an at sign.

## What Changes

- Verify retained owner evidence at bootstrap for every consumer, independently of import expiry.
- Handle write and flush failures for account, invitation and device reports. Identify durable changes when reporting fails.
- Restrict relay credential rejection to the authority while preserving existing connection constraints.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `nostr-account` covers owner evidence at startup and account display failures.
- `verified-invitations` covers invitation output after issuance.
- `linked-devices` covers device reporting and completed enrolment or withdrawal.
- `nostr-discovery` distinguishes relay credentials from path and query data.

## Impact

Changes affect account storage, command orchestration, discovery URL parsing, tests and user documentation. Existing flags, environment variables, successful output, wire and storage formats and dependencies stay unchanged.
