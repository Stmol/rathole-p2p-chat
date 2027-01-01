# Proposal

## Why

The owner can publish devices, but cannot review and publish a public name in the TUI. A kind 0 update replaces the entire previous profile and can erase metadata written by another client.

## What Changes

- Offer independent, initially unchecked name and device choices in one owner review. Keep local edits private and sending subject to final confirmation.
- Compare signed local history with bounded, disclosed reads before signing. Preserve handles, unrelated fields and tags. Refuse uncertain replacements.
- Dispatch and report each approved kind independently, including per-relay retries, cancellation and restart.
- Protect known metadata across both CLI and TUI publication orders while preserving the explicit single-relay CLI contract.

## Capabilities

### New Capabilities

### Modified Capabilities

- `nostr-discovery` — extend interactive consent, protect complete kind 0 documents and run independent publication jobs.

## Impact

Affects Profile, session orchestration, discovery, SQLite v5 operations and operator guidance. Uses existing owner credentials, event validation, policy and retry limits. No change to CLI flags, chat protocol, grants, private naming, default destinations or schema. Search by name and background refresh are separate work.
