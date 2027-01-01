# Design

## Context

The stage 13 lookup takes a supplied public identifier or maps an address, checks signed evidence and prepares a single consumable decision. The friend session owns cancellation and invalidation. Stage 14 adds scheduled reads that yield to interactive work. The initial text query has no known author, address or authority to write history.

### Stage 15 route decision

[Read-only measurements](verification.md#route-evidence) found 20 signed, locally matching Ditto results for each of Bob, Alice, Александр and Алиса, with zero results for a random control. Two isolated PTY clients and two loopback WebSocket relays then tested writes. A name sent only to A was absent from B during observation. After explicit publication to B, a separate kind 0 search with limit 20 returned the exact event ID for each alphabet. Two renames per account produced the new signed IDs while retaining the original handles. The roster was verified separately on A. The local run recorded 10 EVENTs, 10 OKs and 76 completed requests including 24 searches.

Support explicitly selected indexes. An operator receiving kind 0 can index public metadata. The index receiving text learns the query, and operators consulted by key learn the selected account. These checks involved no external publication. Neither Primal-to-Ditto replication, Ditto write access nor public indexing delay was established. No release claim depends on them.

## Goals / Non-Goals

**Goals**

Keep browsing temporary, enforce consent for each disclosure and reuse the exact account verification and approval path after selection.

**Non-Goals**

No changes to publication, ordinary relay defaults, storage formats, automatic refresh scope, chat transport or CLI. No autocomplete, implicit probing, global ranking, identity inference from text or automatic trust of addresses in metadata.

## Decisions

1. **Classify once before offering a network route.** Keep input masked through submission and use a redacted query type. Reject secret prefixes anywhere case-insensitively, hexadecimal key runs, Iroh identifiers and unsafe text before exposing a preview. Route address-like input to the strict address reader and public identifiers to the canonical NIP-19 reader. Reserve malformed identifier forms against fallback. Reuse public label constraints for remaining text. Trying text after a failed direct parse would disclose pasted keys.
2. **Use two explicit previews.** Offer distinct search-enabled destinations and a request-local Ditto option using the public DNS checks for additional hints. Deduplicate by URL. Start with an empty selection and enforce the existing eight-relay bound. Revalidate choices against the current request and policy. After selection show which ordinary relays will learn the key for both event kinds and which additional index can receive a profile-only query with separate approval. Never send a roster query through an index-only choice. A shared implicit relay list would expand both disclosures.
3. **Extend the existing WebSocket exchange.** [NIP-50](https://github.com/nostr-protocol/nips/blob/master/50.md) permits relay-specific matching. Use one kind 0 REQ per approved destination with search text and limit 20. Share the ten-second deadline, 64-message and 64 KiB limits, subscription checks, TLS and cancellation paths. Map explicit rejection of search to a fixed unsupported result. Do not infer capabilities from emptiness or expose operator messages. A network probe before approval would disclose activity.
4. **Choose a profile before matching.** Group authenticated events by author and ID. Include newer signed observations from interrupted streams and relevant retained history when excluding stale versions. Require the latest unique ID from a completed subscription. Apply the existing metadata safety rules, then match literal substrings in name and [display_name](https://github.com/nostr-protocol/nips/blob/master/24.md) using Unicode simple case folding. Use the already locked regex library with escaped text so Greek sigma variants compare equally and query punctuation has no pattern semantics. This excludes biography matches and permits an unchanged handle after a rename. Keep stable result order independent of network completion, limit after deduplication and show distinguishing account fragments. Discard temporary observations with the request.
5. **Keep the account filter separate from trust.** The session owns the candidate list and resolves selection against the active request. A candidate is a distinct lookup target. Converting its key to typed npub input would activate the supplied-key shortcut. Pass the comparison requirement into the TUI projection and check it again on commit. Preserve explicit Link, withdrawal, restoration and existing address rules. A new search or changed review loses previous comparisons.
6. **Revalidate by key.** Use the existing concurrent profile and roster checks with a separate set of approved profile recipients. Count actual evidence subscriptions before dispatch, including any extra profile lookup. Require both kinds for this recheck and keep the optional-profile budget rule for direct keys. Compare the selected event with the confirmed profile, exposing changes and withholding stale or unconfirmed labels. Only the key lookup can retain required evidence or update an active friend. A valid current roster and independent key confirmation remain necessary for a new grant. No roster means no approval.
7. **Reuse foreground ownership.** Extend the single friend session and typed command/effect flow. Cancelling or replacing work drops its future, invalidates the selection and prevents late results from acting. Daily writes yield throughout previews, browsing and approval. Reuse viewport checks so essential disclosures and the full key can be inspected before confirmation.

## Risks / Trade-offs

Review confirmed three additional edge cases. Check embedded base32 transport identifiers even without a word boundary. Honour a saved disabled index over its one-time suggestion. A CLOSED machine prefix takes precedence over human text, and ambiguous notices cannot establish that the relay lacks search support.

- Partial indexes and stale handles → show coverage and current details separately, keep direct lookup available.
- Ambiguous names and lookalike keys → show distinguishing fragments and require independent full-key comparison.
- A malicious relay can send arbitrary text or ignore filters → bound responses, authenticate locally and use fixed error categories.

## Migration Plan

Deploy after the direct lookup and refresh changes. No stored state is added. Reverting the search change leaves ordinary lookup, SQLite v5 and separately approved permissions intact.
