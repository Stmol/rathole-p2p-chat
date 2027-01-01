# Proposal

## Why

Adding a friend by key currently fetches devices but leaves the user to remember a key or invent an alias. The signed profile cache and approved relay search can supply a name while keeping permission decisions tied to the account.

## What Changes

- Fetch kind 0 and the Rathole roster together in interactive lookup, with one destination review, cancellation path and deadline. Keep direct lookup usable without a name. Keep address checks strict.
- Show a safe public name separately from address verification before approval. Cache a new friend's profile with approval or conversion. Let an existing friend receive a rename through a user-requested lookup, independently of device approval.
- Keep aliases first, distinguish duplicate labels and remove a verified badge when a signed update drops its address. Preserve pinned identities, conversations and grants.
- Keep startup offline for friend names. Leave standalone refresh, scheduling and text search to later changes.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `nostr-discovery` — optional signed names during key search, mandatory proof during address search and safe reuse for active friends.
- `contact-identity` — label order, duplicate names and separate public name and address presentation.

## Impact

Affects application lookup, relay evidence selection, SQLite v5 writes, session contact projections and TUI components. Reuses existing dependencies and storage. No change to CLI commands, wire formats, environment variables, relay defaults, owner publication consent or background permissions.
