# Proposal

## Why

One unavailable Nostr relay currently prevents discovery. Changes 07–09 need bounded lookup, safe sharing and durable publication outcomes without widening a user's disclosure or granting access during a search.

## What Changes

- Separate Nostr search preferences from Iroh, explicit publication consent and approval to share public NIP-19 hints.
- Combine concurrent replies with verified local history. Keep signed evidence even when a relay disconnects before EOSE. Distinguish an unavailable address check from confirmed reassignment.
- Publish one owner-approved signed roster to exact destinations. Persist individual attempts and acknowledgements, stop obsolete retries and expose renewal status.
- Keep explicit CLI operations single-relay and one-shot. Preserve offline invitations and existing chat during discovery outages.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `nostr-discovery` — concurrent evidence selection, address refresh, profile exchange and scoped publication.
- `application-configuration` — versioned Nostr relay preferences independent of transport.
- `sqlite-storage` — upgrade verified profiles to retain discovery evidence, address bindings and publication decisions.

## Impact

Change 06 follows account-based contacts. It affects discovery, domain values, application services, settings, SQLite, tests and operational documentation. Older clients cannot read the upgraded internal documents. No changes to CLI syntax, environment variables, v1 frames, contact approval commands or secret storage. Screens and clipboard integration remain with 07–09. No public writes during verification.
