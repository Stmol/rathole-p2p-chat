# Proposal

## Why

An account already works offline, but choosing a local name, sharing the correct identifier and controlling publication should be possible without leaving chat. Change 07 exposes the scoped discovery operations from Change 06.

## What Changes

- Offer offline setup with a local display name and public discovery off. Let existing users reach chat without completing setup.
- Add a keyboard-accessible Profile showing the account npub and role. Copy only the npub by default. Allow optional nprofile export after separate review of the exact safe hints.
- Let the primary review, approve, refresh and stop a specific publication. Report per-relay outcomes, expiry and explicitly authorised retries across restarts without blocking chat.
- Preserve the local name in the verified profile alongside existing decisions.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `nostr-account` — first TUI setup and local Profile for primary and linked devices.
- `nostr-discovery` — interactive sharing, publication review and live scheduling.
- `sqlite-storage` — verified upgrade and local display name storage.

## Impact

Depends on `multi-relay-nostr-discovery`. Changes affect TUI components, application startup and chat session, discovery services, SQLite, tests and documentation. SQLite v4 is a one-way internal upgrade. CLI behavior, environment, settings format, legacy contacts, credential stores and protocol remain unchanged. Friend review, settings editing and the full transport identity audit stay in Changes 08–10.
