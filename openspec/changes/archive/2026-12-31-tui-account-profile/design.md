# Design

## Context

See [the roadmap](../../../docs/nostr-contacts-and-configuration.md) §§2, 3, 5, 6 and 8. This design targets Change 06, currently in progress. Reconcile its final services and v3 schema before applying. Startup drops signing authority and hands the locked ContactBook to SessionRuntime. The current publication review borrows that book exclusively. The current clipboard effect reports every success as a copied peer ID.

## Goals / Non-Goals

One verified profile and one writer serve startup, running chat and Profile. Keep the Nostr name local. Publish only the Rathole roster. Leave kind 0, NIP-05, friend approval, settings editing and unrelated identity surfaces alone. The existing TUI identification and linked restart scenarios remain in force until Change 10.

## Decisions

### TUI

Use the existing overlay and context menu with a Profile entry reachable even on an empty list. Keep Contacts and Relays shortcuts intact. Offer Welcome whenever the verified name is absent, including CLI-created and upgraded accounts. Esc skips for this session. This avoids inferring first use from credential creation or recording a setup flag. Continue commits a validated name before opening optional publication review. Existing jobs retain their real status even with no name.

Keep editor, cursor, scroll, selection and pending view identity in component state. Map Tab and BackTab, arrows, Enter and Esc through InputContext and Action. Trap text and paste in the active field. Preserve draft and focus when dismissing. Use typed props, UiConfig and theme. Wrap or scroll full values and disclosure, suppress hidden actions when a resize prompt replaces the form. Reject unsafe paste and recognisable Nostr secret input before echo, persistence or logging. Never render raw service errors, signed JSON or peer IDs in these flows.

### Runtime

TuiApp emits typed UiEffect intents and applies UiCommand results. Use distinct single-use review identities for share and publish. Keep immutable review data and consent operations in the application. Cancel obsolete previews on edit or dismissal and ignore late completions by request identity. Closing Profile after approval leaves the authorised job running. Stop publication revokes it explicitly.

| Intent | Application response |
| --- | --- |
| Open or save name | Verified public snapshot with name, npub, role and local status, or a safe operation error |
| Copy Nostr ID or share without hints | Offline bare npub through the application clipboard path |
| Select hints, then confirm | Checked full npub and ordered public URLs, then one copy result for the matching review |
| Prepare or refresh, then confirm | Disclosure, npub, counts, revision, expiry, exact targets and retry scope, then committed status |
| Stop or observe publication | Reconciled status with individual outcomes, next attempts and renewal state |

Use Change 06 SharePreview with explicit selection from configured safe candidates, no preselection or automatic DNS. Reject invalid settings at load as before. Exercise token-bearing URLs at the hint boundary without weakening the settings parser. Keep unsafe hints out of previews. Reuse one [arboard clipboard](https://docs.rs/arboard/3.6.1/arboard/struct.Clipboard.html) path with content-specific results, retaining ownership while the session runs where required. Build profile text from verified application values only.

Extend the session repository boundary around the existing book. Replace the long mutable review borrow with an owned, consumable review held by the application. Recheck account, role, current signed bytes, consent generation, time, destinations and retry choice against verified state on approval. Do not retain a signer, reissue on confirmation, invoke CLI commands or reacquire the profile lock. A linked device never obtains signing authority. Keep pending bootstrap blocked. Warn before preparing a local renewal that superseding an event invalidates its old retries even if the new review is dismissed.

Offer eligible configured targets together with exact URLs. Use the existing retry policy for the opt-in explanation, at most two transient retries after 5 and 30 seconds, including across restart. Keep one schedule in Change 06. Reconcile settings at startup and drive due work immediately and on status changes without needing Profile open. Distinguish an approved unsent initial attempt from a retry. Never re-send a reserved one-shot attempt. Show off, unconfirmed, partial or complete based on committed state, with due in the final 24 hours and expired separately.

Serialize mutations through the session owner. Keep review waits, DNS, sockets and timers outside repository borrows and transactions. Poll bounded detached work alongside chat events. Reserve due submissions once per round, record individual results through the book, reject obsolete receipts and recalculate wakeups. Cancel outstanding work on shutdown with bounded waiting. Surface network failures independently of chat. Preserve the existing fail-closed path for unverified storage.

### Storage

The transition from a clean owner to a pending device request replaces the
account pin. Clear the old local display name in the same transaction. Pending
profiles must remain unnamed, and the linked account starts without a name.
Roster renewals for the same account preserve the name. Reject embedded Nostr
secret prefixes before echoing or persisting a name and when reading it back.

Add one nullable TEXT display_name column on the singleton local row via [SQLite ADD COLUMN](https://www.sqlite.org/lang_altertable.html). Use the same installation step for fresh and upgraded stores so exact schema checks agree. Keep the public presentation value in the verified snapshot outside credential proofs. Reuse the domain Alias validation for the local label. NULL means unset. A separate profile table or duplicate consent flag would add independent state without a second owner. Name edits use the existing stale snapshot and uncertain commit checks without rebuilding transport.

## Risks / Trade-offs

- Partial publication or lost acknowledgements → report only verified local evidence and explain remote retention.
- Delayed input competing with settings edits → invalidate previews and require another review. Change 09 must use the same policy reconciliation.
- Long names or addresses hiding disclosure → test keyboard review through resize and verify clipboard values independently of rendered wrapping.

## Migration Plan

Finish any adoption using the original candidate schema and digest. Reject unexpected names on new migration candidates. Keep readers for prior versions, including v3. Under both locks verify the full source, add the field and update the schema version in one transaction. Reopen and compare all verified decisions including counters, bindings, publication generation and retry history. On interruption retry only a verified original or use the verified complete result. Stop on mismatch. Older binaries cannot use v4. Recover forward with matching credentials and markers, never by recreating identity or dropping history.
