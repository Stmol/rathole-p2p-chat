# Design

## Context

The running session in `src/application/chat_session/contacts.rs` uses the peer field of the same device view that details renders. The TUI also receives its own peer, has an identity overlay and an independent add editor, and the session accepts generic copy and persist effects. Changes 08 and 09 add public friend review and settings surfaces. Integrate against both before final verification.

## Goals / Non-Goals

Keep endpoint routing and authorisation intact while eliminating endpoint presentation. Existing signed documents, diagnostic files and explicit technical commands retain their formats. No new linking UI, identifier format, persistent device nickname, discovery policy or chat synchronisation.

## Decisions

1. Keep peer mappings with the session. Project contact and grant identities, verified role, local labels and connection observations into typed public views. Reuse the grant number for stable differentiation while a grant lives. Never infer primary status for an independent contact. Selection and delayed actions use the grant instance, never row position or label. Preserve the existing review labels and account comparison rules. Merely hiding a details row leaves other renderers able to print the same ID.
2. Use the existing Profile and Add friend flows. Remove obsolete command, effect, editor and overlay branches and any remaining endpoint persistence or copy helpers used only by them. Keep loading, upgrading and administering legacy grants. Restrict identity clipboard effects to an account or a reviewed share. A generic string effect can silently reintroduce device copying.
3. At the application boundary expose operation-specific safe causes and recovery guidance, keeping full technical context in permitted diagnostics. Check interactive startup and return errors outside the TUI as well as asynchronous notifications, error chains, paths and direct-only failures. Keep the LAN disclosure, socket address and permitted relay diagnostics. Do not filter the terminal buffer for hex strings. Filtering destroys messages and misses wrapped and abbreviated identifiers.

## Risks / Trade-offs

- A stale device selection could revoke the wrong grant → exercise reorder, replacement and cancellation with identical aliases.
- A negative screen assertion can pass on a blank frame → assert expected controls, role or failure alongside absence of full and abbreviated fixture IDs across wrapped lines, scroll positions and resizes.
- One host cannot establish cross-machine reachability → record actual topology and the outstanding physical test separately.

## Acceptance matrix

Use one Mac with separate real client processes and isolated disposable development homes and logs for Alice, Bob and a secondary. Never copy secrets or profiles. Prepare independent legacy and linked fixtures separately. A controlled loopback Nostr service can be provisioned before the run. Record any such setup separately from verification of shipped defaults. Keep the ordinary journey inside the TUI without commands, JSON exchange, manual relay selection, config edits or transport IDs. Do not publish externally without permission.

| Step | Exercise | Evidence |
| --- | --- | --- |
| 1 | Launch both, choose local names, continue privately | No publication until separate consent |
| 2 | Enable discovery with consent and exchange Nostr IDs | Each approved publication confirmed and clipboard equals intended npub |
| 3 | Find and approve one another, including deliberate Link of a pre-existing independent contact | Cancellation leaves access intact, confirmed conversion preserves conversation and draft without duplicate grant |
| 4 | Exchange messages both ways, inspect menus and narrow layouts | One conversation per person, correct receipts, no generated endpoint identities |
| 5 | Restart both | Contacts and settings survive, transcripts remain temporary |
| 6 | Stop discovery while Iroh remains connected | Existing contacts still exchange messages despite lookup failure |
| 7 | Exercise Bob's linked device, then accept its withdrawal and restart | One destination per send, no replay after lost receipt, withdrawn grant stays absent |

Check endpoint continuity separately via public technical diagnostics before linking and after restart. Compare exact account stdout independently. Use deterministic transport tests for lost receipts or other faults that cannot be induced reliably live and distinguish them from observed runs. A second physical Mac is unavailable for this plan. Keep two-Mac acceptance explicitly unverified until repeated on separate machines.

## Migration Plan

Integrate after 05, 07, 08 and 09. Replace producers and consumers together without modifying stored grants. Rollback uses a build compatible with the same profile and settings schemas, without restoring stale permissions.
