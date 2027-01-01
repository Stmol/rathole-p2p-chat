# Proposal

## Why

After a friend changes a public name, the cached label can outlive that name. Checking all friends exposes a contact graph to relay operators, so a one-time request and ongoing permission need separate decisions.

## What Changes

- Offer a one-time, profile-only check for an active account friend alongside the existing combined lookup and explicit address recheck.
- Offer an independent, initially disabled daily check for active account friends. Explain which keys each selected operator learns. Never expand consent through relay settings, hints or previous searches.
- Resume due work during chat and after restart, yielding to manual work and approvals. Bound retries, distinguish empty responses from failures and flag unconfirmed cached names as stale.
- Keep signed history, aliases, address associations and conversations intact. Apply a confirmed rename or cleared name without granting, withdrawing or restoring device access.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `nostr-discovery` — scope manual and scheduled profile reads, protect active reviews and permit separately approved due checks on session start.

## Impact

Depends on the completed `resolve-nostr-contact-names` change. Affects discovery, SQLite v5 transactions, chat session scheduling, relay edits, friend details, Profile and user documentation. Reuses the existing refresh tables, bounded relay reader and signed profile checks. No change to relay defaults, CLI, environment variables, wire protocol, credentials or stored formats. No publication or text index is involved.
