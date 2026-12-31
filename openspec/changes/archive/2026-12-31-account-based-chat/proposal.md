# Proposal

## Why

Change 04 gives a contact a stable identity, but the chat bridge still flattens permissions into endpoint rows. This splits conversations across devices and can attribute delayed work to a later owner of the same endpoint.

## What Changes

- Replace manual endpoint selection for sending with one conversation and one explicit submission per local contact. Keep device details and scoped controls.
- Bind authenticated traffic and queued work to the original grant. Preserve accepted text and submission outcomes through retirement while ignoring obsolete session state.
- Select one eligible device before admission. Explain an explicit lack of reciprocal approval and apply it to subsequent manual sends. Never forward a rejected or uncertain message.
- Verify reassignment, regrant, transport replacement, lost receipts and asymmetric approval with three isolated profiles.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `verified-invitations` — replace individual device selection in Per-device chat delivery with automatic single-device routing.
- `chat-submission` — group presentation by local identity, bind work to grant instances and distinguish reciprocal rejection from uncertainty.
- `contact-connection-diagnostics` — scope existing session evidence to individual devices inside a grouped row.

## Impact

Depends on the verified decisions in `account-based-contacts`. Affects the chat transport, application bridge, TUI model, components, fixtures and documentation. No new dependency, schema, persisted chat state, wire change, CLI or environment change. Interactive friend review and live conversion belong to 08. The transport identity audit belongs to 10.
