# Proposal

## Why

A Rathole peer ID identifies a single Iroh installation. Users need a stable account identifier before they can prove ownership of additional devices.

## What Changes

- Automatically initialise a local Nostr account on first TUI startup, including upgrades with an existing device. Reuse it across starts and fail visibly on lost or inconsistent account credentials.
- Add `rathole account` to initialise or inspect the same account offline and print its full NIP-19 npub. Show the public account separately from the local peer ID in the TUI.
- Keep production keys independent in the OS keychain. Derive a development-only account without another plaintext key file.
- Preserve existing commands, flags, environment selections, contacts, Iroh authentication and CBOR v1. Invitations, device authorisation, recovery and discovery are separate work.

## Capabilities

### New Capabilities

- `nostr-account`: local account continuity and public identity display.

### Modified Capabilities

## Impact

Application bootstrap, storage, typed identities, CLI and TUI composition, user documentation and dependencies for Nostr keys and development key derivation. No Nostr network traffic or contact migration. A missing development device key now requires explicit intervention if an account marker exists.
