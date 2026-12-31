# Proposal

## Why

People can share an account in the TUI but still need an offline command to approve a friend. An existing device-only contact also needs a safe way to become an account contact without losing the live conversation.

## What Changes

- Add background search by npub, nprofile or NIP-05 address with destination disclosure, optional hint consent, cancellation and source outcomes.
- Add an explicit TUI approval path bound to the independently checked key, exact fresh roster and local decisions. Require a separate Link action to convert one eligible device-only contact.
- Show a single friend with local alias, address status, account and device details. Support copying the npub, renaming, refreshing and removing without restart. Warn about reassigned addresses and restored access.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `verified-invitations` — extend explicit account approval and roster update warnings to interactive review while retaining both CLI paths.
- `nostr-discovery` — expose permitted search, refresh, request cancellation and address status in chat.
- `contact-identity` — manage local friends and reconcile verified decisions with the running conversation.

## Impact

Change 08 depends on account-based-chat (05), multi-relay-nostr-discovery (06) and tui-account-profile (07). Integrate their contact book, SQLite edits, discovery reviews, session runtime and TUI components. Preserve the CLI, environment, legacy formats and v1 wire protocol. No new dependency or schema is expected. Settings and the application-wide transport ID audit remain separate changes.
