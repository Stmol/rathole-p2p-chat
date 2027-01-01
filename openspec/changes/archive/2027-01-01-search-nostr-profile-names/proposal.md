# Proposal

## Why

Someone who knows only a friend's public name cannot currently find their account in Add friend. The stage 15 checks demonstrated a reproducible route through an explicitly populated profile index, with a separate device lookup and no assumption of cross-relay replication.

## What Changes

- Classify masked friend input offline. Keep identifiers on their strict direct routes and never disclose rejected input.
- Offer a one-time choice of search-enabled relays and the Ditto index for name queries. Show recipients and require explicit consent before sending text.
- Show up to 20 distinct signed matches across sources. Check both name fields locally, distinguish namesakes and disclose gaps in coverage.
- Preview a separate lookup for the selected key, fetch the current profile and Rathole roster, disclose changes and require independent full-key comparison before approving an unfamiliar account.
- Preserve direct lookup, publication, refresh, identity and access decisions during an index outage.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `nostr-discovery` extends interactive friend discovery with a private input boundary, consent for index queries, temporary candidates, independent revalidation and approval rules for discovered keys.

## Impact

Affects the friend domain and TUI, discovery transport, application lookup, live session, tests and user documentation. Uses the current Nostr and WebSocket libraries and SQLite v5 evidence model. No new default relay, schema migration, CLI, environment, contacts format or chat protocol change. Search offers no guarantee of publication, indexing, global freshness or reachability.
