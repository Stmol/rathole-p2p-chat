# Design

## Context

Change 03 is a prerequisite. Its adoption record and `sqlite-v1` marker identify the authority switch. SQLite's `user_version` identifies the schema separately. The v1 manifest in `src/storage/sqlite/schema.rs` contains local identity, approvals keyed by account and grants keyed by peer with nullable account. Neither v1 nor the device-only TOML document stores an alias. `Snapshot::contacts` currently expands approvals into endpoint rows and `Repository::replace` compares endpoint ownership.

## Goals / Non-Goals

Provide one authoritative identity and permission model behind existing endpoint views. Keep chat selection, delivery and wire contracts intact. No new CLI, TUI approval flow, profile fields, remote aliases or message persistence.

## Decisions

### Persistent ownership

Use separate validated positive integer types ContactId and GrantId, allocated from durable checked high-water marks inside the writer transaction. Never recycle committed IDs. PeerId cannot identify a person after reassignment, and ContactId plus PeerId cannot distinguish a regrant to the same person.

Keep local identity and approvals with canonical signed evidence. Add contacts keyed by ContactId with optional alias and unique nullable account referencing approvals. Replace grants with peer as primary key, unique GrantId and mandatory contact reference. Derive account ownership through that contact, eliminating the old independent account column. Verify every approval has exactly one contact, each unlinked contact has exactly one grant, and all signed grants belong to active roster members. Keep existing limits and verify counters, canonical inputs, local role and proofs on each snapshot. Compare the full schema manifest including generated indexes. Retain STRICT tables, [enforced foreign keys](https://www.sqlite.org/foreignkeys.html) and the existing journal and sync policy.

Represent device-only and verified contacts as distinct domain variants. Keep the v1 file adapter separate. Expose one immutable lookup from authenticated peer to committed contact and grant instance. Continue projecting endpoint rows for chat. Replace whole-list authority changes with typed edits checked against the reviewed snapshot. Preserve unchanged grant IDs during roster updates instead of deleting and reinserting all grants. Delete a removed independent contact and issue new IDs on a later independent add. Retain verified identity, alias and evidence even without active grants.

Proposed local alias policy is 1–128 UTF-8 bytes, nonblank, no control characters, line separators or bidirectional formatting controls. Reject invalid text without echo or repair. Clearing is a distinct action. Use a stable label such as `Contact 17` derived from ContactId for an unnamed independent contact. Keep terminal sanitisation at rendering boundaries.

### Conversion as a separate decision

Reuse ConfirmedInvitation, existing review warnings and successor checks. Ordinary acceptance rejects independent collisions. Generic contact edits cannot convert, transfer or create signed grants. Provide an internal application review operation under the held profile lock. It returns the full npub, verified event identity, active and withdrawn devices, additional permissions and exact matching contact and grant. Require a distinct consuming confirmation of that review for conversion. No flag, automatic match, CLI inference or TUI entry point. Test this operation directly through the application boundary.

Reject a pre-existing account even with zero grants because linking it would merge identities. Require exactly one active independent match and no competing owner. Inside the existing [immediate transaction](https://www.sqlite.org/lang_transaction.html), recheck the complete reviewed snapshot, expected author, evidence, current import window and ownership. Retire the independent grant, store the approval, link the same contact and issue fresh grants together. Revalidate before commit. No external I/O or prompts inside the transaction. Preserve the contact key for selection and conversation continuity.

### Removal and downstream boundaries

Keep per-device removal. Add a separate whole-contact decision under the same lock. Gate affected admissions during mutation, publish only verified committed grants, stop removed sessions and cancel their reconnects. Fail closed on cleanup failure, stopping chat if isolation cannot be guaranteed. A confirmed rollback preserves prior decisions. On an uncertain write discard the handle, reopen under lock and compare complete prior and proposed states including IDs. Report unresolved uncertainty and stop affected access. Never replay a mutation automatically.

Change 04 proves different ownership instances across A → B → A. Change 05 must capture these at authorisation and carry them through queues. Its delayed-event test delivers accepted text once to the original conversation, updates only the original submission from its receipt, ignores retired status and leaves B untouched, also after regrant to A. Its three-profile test owns primary rejection, manual secondary choice, recovery and rejection ordering. Change 08 supplies interactive review, cancellation and live conversation continuity.

## Risks / Trade-offs

- A short identity-only inspection could race an upgrade → release the inspection lock before acquiring profile then identity locks, recheck state and reuse held locks. Preserve the completed v2 inspection path.
- Rewriting a staged v1 database would invalidate Change 03's recorded digest → finish the original verified adoption before schema conversion.
- Whole-file rollback cannot be detected from database counters alone → never revert to stale backups or legacy documents as a recovery shortcut.

## Migration Plan

1. Preserve the exact v1 reader and Change 03 adoption checks, including interrupted staging and installed candidates. New profiles use v2 directly. Keep inspection-only operations free of bootstrap.
2. With both locks, verify the adopted v1 identity against credentials and load all decisions. In one immediate transaction revalidate v1, allocate contacts in canonical order by account and independent peer, then grant IDs by peer. Leave aliases absent. Install v2 and update user_version together.
3. Compare the verified v2 projection against v1 before commit and after reopening, including signed bytes, role, withdrawals, removals and every active owner. Do not expose permissions during transition.
4. On failure verify rollback or resolve an uncertain outcome under lock. A verified intact v1 can be upgraded on a subsequent launch. A complete v2 remains authoritative. Reject unknown versions and inconsistent or missing stores. Document the one-way upgrade and recovery without changing adoption markers or copying credentials.
