# Proposal

## Why

A local npub alone gives contacts no proof that an Iroh endpoint belongs to that account. A signed invitation lets users approve the account and its consenting device privately before starting chat.

## What Changes

- Add offline `rathole invite create`, `rathole invite inspect` and `rathole invite accept <expected-npub>`. Verify the author's signature, the device's consent, time window and explicit account confirmation.
- Store approved public evidence separately from device-only contacts. Keep revision history to reject rollback and conflicting claims.
- Connect accepted contacts to real Iroh chat, show the verified association in Details and persist removals. Exclude concurrent profile edits during a TUI session.
- Do not publish invitations or change the v1 contacts format, wire protocol, transport authentication or delivery policy. Additional devices and public lookup are separate changes.

## Capabilities

### New Capabilities

- `verified-invitations`: signed account-to-device invitations, explicit acceptance and local chat permission.

### Modified Capabilities

## Impact

New CLI operations, application-level account signing, Iroh device evidence, profile locking, a versioned public contact repository and TUI contact details. Reuse rust-nostr, Iroh, Serde and existing storage conventions. Users must exchange approvals in both directions for two-way chat.
