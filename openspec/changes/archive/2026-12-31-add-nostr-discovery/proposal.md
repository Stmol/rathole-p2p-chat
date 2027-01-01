# Proposal

## Why

Today a friend needs a privately exchanged file to import a signed device roster. An owner who wants to be discoverable should be able to publish that same evidence and let friends find it by account key or a domain name they control.

## What Changes

- Add explicit primary-device publication to one operator-selected Nostr relay. Publish active and withdrawn device identifiers only on request, with optional verified NIP-05 metadata.
- Look up an account by full npub or a checked NIP-05 identifier without changing a profile. Require matching domain and signed profile evidence for names.
- Add a discovered contact only with independent confirmation of the account key and all existing signature, freshness, local permission and revision checks.
- Document name hosting, disclosure risks, expiry, manual updates and local-only verification fixtures.

## Capabilities

### New Capabilities

- `nostr-discovery` covers opt-in publication, bounded relay lookup and verified domain identifiers.

### Modified Capabilities

- `verified-invitations` allows explicit approval of discovered rosters through the same admission path as offline invitations.

## Impact

New CLI subcommands, application coordination and bounded WebSocket and HTTPS adapters. Use the existing rust-nostr event and device verification path, contact repository and Tokio runtime. Add maintained WebSocket support and direct HTTPS dependencies. No changes to v1 chat, device linking, transport relay configuration, persisted formats or default startup.
