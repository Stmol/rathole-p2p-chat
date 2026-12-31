# Proposal

## Why

Relays advertises and accepts contact commands while hiding the Nostr shortcut. Nostr offers removal on protected rows, and Apply loses the editing context, forcing users to navigate back for each change.

## What Changes

- Show `n Nostr` in compact and full Relays hints. Restrict contact shortcuts and hints to Contacts while preserving global commands and text entry.
- Offer Nostr removal only for a selected user relay.
- Return to the originating editor and row after Apply using the confirmed settings revision. Keep failures, warnings and edit blocks visible.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `application-configuration` — define context-sensitive relay controls and navigation after applying settings.

## Impact

TUI input, footer, settings and menu state, outcome handling, regression tests and user documentation. No dependency, CLI, storage format, transport or consent changes.
