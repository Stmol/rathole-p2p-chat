# Design

## Context

The v4 discovery reader authenticates the owner roster in local.proof and checks a single generation, scope digest, relay outcomes and reservation receipts. The signed event is implicit. Snapshot equality protects edits and recovery. Adoption also reads older candidate databases before upgrading them.

## Goals / Non-Goals

Keep one verified database and a single atomic write boundary for permissions and discovery decisions. Deliver production storage operations exercised on disk. No new network operations, signing workflow, refresh timer, provider, Ditto entry, name rendering, search or changes to one-shot CLI publication.

## Decisions

### Versioned snapshots

Keep exact v3/v4 discovery manifests and verification for input only. Decode old rows into the common typed snapshot after verifying legacy digests and receipts. Compare logical decisions including retained generation after opt-out. Comparing raw checksums would fail when v5 binds additional fields. Preserve exact table and index verification, STRICT tables, foreign keys, integrity checks, existing journaling and sync policy. Separate files would lose atomicity with grant removal.

### Publication

Use two mandatory publication rows keyed by a closed kind (0 or 32187), each with nonnegative generation. Inactive rows have no approval, scope, retry or targets. Active rows require owner authority, positive generation, exact signed event bytes, matching event ID, scope and explicit retry policy. Keep roster proof equality and window checks specific to 32187. An approved metadata event authenticates against the local account independently of any cache or draft.

Key publication_targets by (kind, relay), reference publication by kind and verify its generation and event ID against the parent. Bind those values, approved bytes, retry and ordered destination set into the scope. Reuse target checksums and reservation matching including relay, attempt and start time. Preserve disabled targets, failure times, outcome rules, positive acknowledgement matching and retry limits per kind. Reject generation overflow, noncanonical URLs, excess targets, inconsistent timestamps and orphan rows. Use typed reservations through completion. Existing startup, status, withdrawal, settings and retry paths operate explicitly on roster work and cannot dispatch metadata. Sharing targets by relay would conflate consent.

### Profile cache and history

Store profiles(account PRIMARY KEY, name, display_name, event_id, created_at, fetched_at, event). Only name and display_name are nullable. Use the existing discovery byte limit, signed evidence parser and checked timestamps. Decode metadata as an object, preserving the complete event including unknown fields and tags. Reject ambiguous duplicate name fields, invalid types, controls and directional formatting. Bound present labels using the existing local label byte ceiling. Compare derived labels, author, kind, event ID and creation time with the event on read and write. Fetch time is local. Require no nip05 for cache storage and keep address verification strict.

Permit self for established roles or an account with active verified grants, including within an approval transaction. Clear friend cache and schedule atomically on final removal. Retain discovery_evidence independently, including conflicts, malformed signed barriers and required predecessors under its existing budget. Never replace account history with cache contents. A single history-as-cache table would expose unapproved candidates or lose evidence. No private keys, candidate lists or query text enter storage.

### Refresh

Use a distinct refresh_relays set keyed by canonical relay under the existing relay count limit. Empty means disabled. Store refresh_checks by stable contact foreign key with checked next eligible time and closed result (success, empty, failure). Validate active account ownership and explicit consent for schedules, clear schedules on withdrawal and reject stale edits through snapshot equality. Pending profiles have no refresh state or cache. Copying lookup preferences would silently extend consent. The repository records decisions only.

## Risks / Trade-offs

- Historical proofs can be expired → verify past attempts at their recorded times and keep existing eligibility checks before any roster dispatch.
- Duplicate event storage → bound every copy and verify independently so replacing cache data cannot change a retry.
- Invalid input or interrupted conversion → fail with operation context, omit untrusted payloads and keep the database for recovery.

## Migration Plan

1. Finish pending adoption under existing locks. Recognise v4 candidates in projection and reject unexpected v5 data in initial imports. Verify schema, role, credentials and complete source before conversion.
2. Re-read under the existing immediate transaction. Route v1–v3 through their established conversions. For v4, replace the two legacy publication tables from verified in-memory decisions using the same definitions as fresh creation. Copy approved local.proof bytes only for actual roster consent. Recompute scoped receipts only from verified outcomes. Initialise all new permissions off and caches empty.
3. Set user_version to 5 inside that transaction, verify and compare full snapshots including effective endpoint ownership before commit. Close and reopen under lock, compare again and release only verified state. No relay access or settings changes.
4. On failure roll back and reconcile against the original or proposed state. Report uncertain commit even if verified and require restart. Stop on any other result. No automatic downgrade, reimport or deletion. A completed v5 store requires a compatible client.

References include the [SQLite table rebuild guidance](https://www.sqlite.org/lang_altertable.html#making_other_kinds_of_table_schema_changes) and the existing rusqlite 0.44 transaction path.
