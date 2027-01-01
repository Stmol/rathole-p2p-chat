# Tasks

## 1. Domain and discovery backend

- [x] 1.1 Add a redacted query type and offline input routing. Test valid identifiers, Latin and Cyrillic text, secret prefixes, raw keys, Iroh IDs, broken identifiers, invalid addresses and unsafe text. Verify rejection never reaches a resolver or relay or echoes the input.
- [x] 1.2 Implement request-local index choices and bounded NIP-50 exchange. Use loopback fixtures to verify the exact kind and limit, selected recipients only, matching EOSE, invalid frames, unsupported filters, timeout, interruption, cancellation and safe error reporting.
- [x] 1.3 Merge authenticated profiles before local matching. Test duplicate authors and namesakes, Cyrillic case, retained handles, biography-only results, invalid signatures, unsafe metadata, stale and competing revisions, interrupted winners, deterministic ordering and the merged limit of 20. Document the selection contract.

## 2. Application and live session

- [x] 2.1 Extend the friend request lifecycle and typed TUI projections for index preview, dispatch, candidates, selection and cancellation. Test stale selections, changed settings, foreground priority over scheduled writes and unchanged persistent state while browsing.
- [x] 2.2 Recheck a chosen author on disclosed profile and roster destinations with separate index consent. Test distinct loopback routes, capacity refusal before dispatch, renamed and unconfirmed profiles, missing devices and preservation of existing history.
- [x] 2.3 Carry the key origin through review and commit. Exercise two Bobs and verify refusal of pinned or mismatched confirmation for new discoveries, successful explicit comparison and approval, cancellation, stale reviews and existing direct-key and address paths. Document the trust boundary.

## 3. TUI and user documentation

- [x] 3.1 Extend Add friend with masked input, explicit index selection and result navigation. Test unchecked destinations, rejection without echo, distinct key fragments, coverage and cancellation across narrow and normal layouts.
- [x] 3.2 Render the second destination preview, changes, missing roster and full-key comparison before explicit approval. Test that selection alone, incomplete inspection or an obsolete comparison cannot confirm.
- [x] 3.3 Update user and developer guidance and Unreleased. Verify the documented controls against the running UI, explain each disclosure, distinguish local route measurements from public coverage and retain direct lookup instructions.

## 4. Integration verification

- [x] 4.1 Exercise the running client with isolated profiles and loopback relays. Verify explicit name search and selection, independent roster checks, cancellation, comparison, approval and restart without external publication.
- [x] 4.2 Review the diff for disclosure, terminal safety, authority and stale-result handling. Run all three Rust checks from docs/development.md, inspect task progress and validate OpenSpec strictly.

## Workflow follow-up

- Sync after stages 13 and 14, preserving their scenarios. Archive this change and verify the resulting specifications and working diff.
