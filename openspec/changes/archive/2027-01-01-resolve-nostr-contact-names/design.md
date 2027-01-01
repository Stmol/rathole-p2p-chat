# Design

## Context

The profile-backed Search currently requests kind 0 only for an address. The detached collector already supports both subscriptions per relay. SQLite v5 has separate event history, signed profile cache, address bindings and grants. Repeated direct lookup of an unchanged roster ends without a second approval. The session currently preserves an address badge on a matching contact and address alone.

## Goals / Non-Goals

Reuse the interactive consent and evidence pipeline. Keep single-relay CLI discovery, owner publication, offline invitations and chat admission independent. No new relay defaults, schema migration, contact scan at startup, periodic task, text search or domain check on key lookup.

## Decisions

1. **Plan before dispatch.** Use the final approved destination set including selected hints. Reserve the existing per-subscription evidence budget for both kinds. Omit optional metadata as a group when only the direct roster set fits, with a specific report. Refuse insufficient mandatory capacity before HTTPS or relay work. A separate follow-up request would extend the deadline and complicate cancellation.
2. **Select by event kind.** Reuse the collector's author and kind checks and the pinned nostr crate's event ID and signature verification. Merge retained evidence before selecting a unique latest profile with matching EOSE. Retain roster predecessors and conflicting signed evidence under existing safety rules. Use the same winner for general metadata and any required address proof. Parsing a display name through the address verifier would incorrectly require nip05. Keep [profile fields](https://github.com/nostr-protocol/nips/blob/master/24.md) distinct from the [address mapping](https://github.com/nostr-protocol/nips/blob/master/05.md). Permit a display-only profile on read.
3. **Choose the write boundary by contact eligibility.** For a new or inactive friend, carry the validated cache entry with the single-use review and save it atomically with the reviewed grants, including conversion. For an active friend, apply the profile from the authorised lookup before exposing the device decision. This covers unchanged, unavailable and pending rosters without treating a rename as a permission change. Use the verified post-write snapshot, preserving grants and publication decisions. Losing the final grant still clears the cache. Never introduce a second cache in the session.
4. **Reconcile the current session.** Project the validated preferred public label separately from the alias and address into contact views and approvals. Rebuild projections from the committed snapshot on completion, including reconciled errors. Preserve a badge only for the same account and association when newer evidence still permits it. Losing a signed address leaves the historical binding available for recheck. Removing the binding here would lose the pinned comparison on the next domain lookup. Only fresh HTTPS and matching signed evidence may restore verification.
5. **Resolve collisions where all contacts are visible.** Use one presentation policy and reserve space for a distinguishing key suffix before shortening identical labels. Keep full keys visible on demand. A display claim, even one containing an at sign, has no authority. The application supplies validated text and stable identifiers. Components receive immutable props.

## Risks / Trade-offs

- A slow optional source can delay a direct review until the existing common deadline. Keep chat responsive and report partial results separately by kind.
- A malicious profile can imitate a friend. Reject unsafe labels at the existing metadata boundary and preserve explicit account comparison, address state and local alias precedence.
- Use the already resolved unicode-width 0.2.3 crate directly for public labels. A name consisting only of whitespace and zero-width characters cannot identify a contact on screen. Checking terminal width in the domain avoids importing Ratatui or maintaining a second Unicode table.
- An authenticated profile can disappear from a relay. Keep earlier cache data distinct from a newly confirmed result. A confirmed newer profile without labels clears its previous public name.
- An address can change while a name is cached. Preserve the existing explicit recheck and reassignment warning. Never follow the replacement key automatically.
- Signed content containing secrets cannot enter SQLite, even as a conflict. Retain every safe competing event and keep a session-only timestamp per affected account to reject equal or older profile and address claims. A restart loses this extra barrier. SQLite v5 has no safe representation for an omitted signed payload.

## Migration Plan

Deploy over SQLite v5. Existing active contacts can use the renamed device and name refresh control after reviewing destinations. No background permission is inferred. Reverting to the preceding v5 build leaves stored grants and verified cache data readable.
