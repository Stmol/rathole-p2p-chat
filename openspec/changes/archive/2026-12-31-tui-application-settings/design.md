# Design

## Context

SessionRuntime already owns SettingsStore and serializes Iroh edits in src/application/chat_session/settings.rs. ContactBook::save_nostr_policy currently adopts another store under the same profile guard. Using that entry point unchanged would leave the session's saved bytes out of date. Profile projects hints and targets from the session snapshot while publication also inspects visible settings. Change 08 plans cancellable searches and reviews.

## Goals / Non-Goals

Maintain one writable settings snapshot in chat and separate authority for durable consent in SQLite. Keep the existing root URL rules for Nostr preferences and the separate explicit CLI contract. Exclude new relay lists, reachability tests on save, account setup, contact changes, diagnostics preferences and the Change 10 identity audit.

## Decisions

1. **Use the session writer.** Extend the existing edit dispatcher with typed Nostr operations. Carry the reviewed version and stable row identity on edits, including Iroh edits. Reject stale actions before side effects, including remove and re-add at the same position. Validate the candidate against the current saved document with existing constructors. Factor the discovery save body to borrow the session store for the same profile lock. Keep standalone adoption confined to offline callers. Reopening the file after each independent writer would lose stale-file protection.
2. **Preserve network-specific effects.** Iroh continues through saved and active mode checks, atomic save, endpoint replacement and exact rollback. Keep its temporary mode outside saved bytes. Never rebuild transport on Nostr edits, including under temporary direct-only recovery with no enabled Iroh rows. Reuse SettingsStore::save_nostr, ContactBook cancellation and verified snapshot reload on both success and failure. Separate withdrawal, file outcome and warning in the returned result. A single success flag cannot represent committed withdrawal followed by failed replacement.
3. **Invalidate before dispatch.** Use current lookup cancellation and Profile review identities, including pending DNS, plus the corresponding Change 08 hooks where present. Retire affected requests on policy change, including expansion, and never rely on equality after a change back. Check current policy and request identity before applying results or confirming. Cancel withdrawn submissions before persistent restriction. Refresh Profile targets, hints and retry scheduling from confirmed state even after a failed save. Keep unrelated approved work independent. On external divergence block both editors and pause dependent work. On unresolved durability or unverifiable profile state use the existing stop and recovery path.
4. **Extend Relays in place.** Preserve existing Iroh controls and notice helpers. Use separate sections and a shared guarded draft input. New Nostr rows default to both flags off to avoid implicit disclosure. Keep user-row removal consistent with Iroh. Project safe origins and distinguish path variants by row labels. Preserve valid Iroh paths internally. Mask input before parsing, use safe field errors and avoid raw URLs in debug output. TuiApp applies confirmed UiCommand data and emits UiEffect intents. Local navigation and drafts live in components/state.rs. Use typed props and existing layout configuration.

## Risks / Trade-offs

- A saved preference may remain enabled after withdrawal → show consent independently and require fresh approval.
- A disabled relay may already have received bytes → explain remote retention and avoid promising erasure.
- A narrow layout may hide disclosure → scroll or require resize before confirmation.

## Migration Plan

Use existing TOML v2 and the current profile database without conversion. Roll back only to a compatible client preserving both current stores. Never restore an older consent snapshot to undo an editor change.
