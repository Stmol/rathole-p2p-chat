# Proposal

## Why

Changes 01 and 06 store both networks in one settings document. The Relays tab edits Iroh only, and the standalone discovery editor would leave the running session's settings snapshot stale.

## What Changes

- Make the existing Relays tab the network settings entry with separate Iroh chat and Nostr discovery controls. Keep the current mode, override and recovery behavior visible.
- Let users add Nostr relays and independently change search and publication eligibility. Explain what each operator can learn and keep consent and URL sharing separate.
- Serialize both kinds of edit through the running session. Update affected previews and stop obsolete work even when a write fails after consent withdrawal.
- Protect URL entry and error reporting and verify restart and failed transport replacement with mixed edits.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `application-configuration` — live settings controls, safe entry and consistent cross-network edits.
- `nostr-discovery` — effects of live preference changes on reviews, consent and pending work.

## Impact

Change 09 depends on 01 and 06. Coordinate with Profile (07) and friend discovery (08) through their existing review boundaries. Affects session orchestration, discovery, settings storage, TUI and documentation. No new dependencies, defaults, format changes, CLI or environment changes, identity changes or wire changes.
