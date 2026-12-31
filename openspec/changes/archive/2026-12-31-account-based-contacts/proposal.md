# Proposal

## Why

SQLite preserves signed evidence and grants, but the application still treats each endpoint as a contact. A friend with several devices needs one durable identity, and linking an existing device must leave no independent permission that can survive a withdrawal.

## What Changes

- After Change 03 (`migrate-existing-profiles`), upgrade verified SQLite v1 profiles atomically to v2. Preserve identity, aliases where present, approval history and every effective permission. Do not infer links from historical membership.
- Assign a stable local ContactId to each device-only contact and each verified account, including retained history. Give each active grant its own identity independent of contact and endpoint.
- Support local aliases, reviewed in-place conversion of exactly one matching device-only contact and whole-contact revocation in the application and repository. Existing CLI operations still reject collisions. No new approval surface opens in this change.
- Expose verified committed ownership for Change 05. Queue binding, grouped conversations and destination selection belong to 05. Interactive review and confirmation belong to 08.

## Capabilities

### New Capabilities

- `contact-identity`: Stable local contacts, aliases, grant ownership and revocation.

### Modified Capabilities

- `sqlite-storage`: Verified upgrade of existing v1 decisions and persistence of contact and grant identities.
- `verified-invitations`: Distinguish an explicitly reviewed single-contact conversion from ambiguous ownership while retaining CLI approval restrictions.

## Impact

Affects the contact domain, SQLite schema, snapshot and decision code, profile bootstrap, application contact operations and their tests. Reuse bundled SQLite and existing verification. The internal upgrade is one-way. Keep contacts.toml v1, peer text, CLI, environment, signing formats, CBOR v1 and per-device chat unchanged. No message storage, discovery changes or new dependencies.
