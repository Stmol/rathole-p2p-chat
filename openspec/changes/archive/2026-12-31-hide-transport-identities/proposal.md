# Proposal

## Why

Rathole still invites users to copy and add Iroh endpoints alongside Nostr accounts. Those actions bypass the ordinary friend review and confuse an installation with the person who owns it.

## What Changes

- Complete change 10 after account-based chat, Profile, friend discovery and application settings (05, 07, 08 and 09).
- Replace the old identity dialog, endpoint copy commands and manual peer entry with Profile, Nostr sharing and Add friend. Keep existing independent contacts usable and eligible for explicit conversion.
- Show account keys, roles and local device labels. Keep transport identifiers out of all interactive output, including narrow layouts, clipboard writes, startup and failure reports.
- Exercise the complete Alice and Bob workflow and record which physical environments were actually tested.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `nostr-account` — public identification and the boundary for all interactive identity output.
- `linked-devices` — separate linked role display from verification of local endpoint continuity.
- `contact-connection-diagnostics` — use distinct labels for device diagnostics and controls and remove device identity copying.

## Impact

Affects the application session, public view data, TUI actions, components, tests and user documentation. No new dependencies, storage migration or change to CLI contracts, environment, technical diagnostics, authorisation, endpoint text format or v1 wire protocol.
