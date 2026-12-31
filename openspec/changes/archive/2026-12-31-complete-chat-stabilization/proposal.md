# Proposal

## Why

The three recovery changes describe how a connected session recovers. The current implementation also changes discovery, launch, admission and shutdown. Review exposed additional races at those boundaries. This change records the existing work and plans the corrections before they are applied.

## What Changes

- Verify Iroh 1.7 and local discovery for direct-only mode, including the signed macOS launch and discovery disclosure.
- Preserve unsent text separately from subsequent edits, report uncertain outcomes, and keep menus consistent with live relay state.
- Preserve admitted work across closure and rebuild, and avoid exposing relay credentials in diagnostics.

## Capabilities

### New Capabilities

- `chat-submission` covers draft ownership, admission, receipts and runtime transitions.

### Modified Capabilities

- `contact-connection-diagnostics` covers recovery guidance and safe relay controls.
- `nonblocking-direct-path-upgrade` covers direct-only discovery and closure ordering during recovery.

## Impact

Cargo dependencies, macOS development recipes, chat session and transport, TUI and diagnostics. The v1 protocol, peer IDs, contact format and public CLI remain unchanged.
