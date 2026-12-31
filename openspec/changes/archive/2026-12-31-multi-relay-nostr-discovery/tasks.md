# Tasks

## 1. Domain policy, settings and sharing

- [x] 1.1 Centralize typed Nostr destinations, bounded selections and distinct search, publication eligibility and sharing decisions. Test existing CLI routing, duplicate normalization, disabled invalid rows, explicit private destinations and rejection of unsafe hints. Document the boundary in the defining modules.
- [x] 1.2 Implement strict TOML v2 and read-only v1 preview using existing adoption and atomic save paths. Exercise fresh and legacy profiles, interrupted upgrade, disabled and empty sets, Iroh edits, overrides and rollback. Record evidence for three or four read candidates in the product plan and document only supported defaults and limitations in docs/development.md.
- [x] 1.3 Add bounded NIP-19 import and explicitly approved preview/export. Verify the official profile vector, malformed TLVs, secret redaction, default bare npub and exact preview round-trip with private, path, query and token-bearing inputs excluded. Document the supported subset.

## 2. Network discovery and evidence selection

- [x] 2.1 Consume typed selections in the existing WebSocket and NIP-05 clients. Verify pinned safe destinations, mixed DNS rejection and no unapproved lookup with local TLS fixtures. Preserve single-relay CLI tests and document the separate hint restrictions.
- [x] 2.2 Collect per-subscription authenticated observations concurrently under a shared deadline. Use real loopback relays to verify overlapping requests, matching EOSE, timeouts, wrong subscriptions, limits, cancellation and retention through disconnect or malformed tails. Document result and shutdown semantics.
- [x] 2.3 Merge complete and incomplete observations with local history. Test both arrival orders for R1 plus incomplete withdrawing R2, preserving successor, same-revision conflict, forged claims, authentic malformed state, invalid consent, expiry and future timestamps. Repeat latest-profile conflicts, mismatches and incomplete kind 0 results. Document review eligibility.

## 3. Application, SQLite and publication

- [x] 3.1 Upgrade verified SQLite v2 to v3 with discovery evidence, address bindings and scoped publication attempts. Test clean creation, prior migrations, interrupted commits, stale writers, corruption and unchanged contact and grant identities. Document recovery in docs/development.md.
- [x] 3.2 Integrate profile-backed lookup, durable evidence barriers and address refresh with serialized mutations. Test restart between incomplete R2 and replayed R1, cancellation, stale reviews, timeout, restored verification and changed HTTPS mapping with no replacement-key relay query or permission change. Document application ownership.
- [x] 3.3 Add owner-only event approval, durable per-relay reservations, matching OK handling and renewal status. Test identical bytes at multiple loopback relays, rejection, partial and missing confirmations, lost commits, private invitation isolation, explicit CLI name publication and output failure.
- [x] 3.4 Implement bounded retry and opt-out across restart. Verify role loss, consent revocation, deselection and re-enable, expiry, budget exhaustion, superseding withdrawal and late acknowledgements with a controlled clock and reopened profiles. Document retry scope, one-shot CLI behavior and remote retention.

## 4. Integration and review

- [x] 4.1 Exercise discovery failure alongside a working local chat session and check that chat still delivers once. Run disposable end-to-end search, publication and restart scenarios without public writes. Confirm explicit CLI commands contact only the selected relay and lookup creates no identity.
- [x] 4.2 Review the diff for unwanted disclosure, unsafe destinations, stale sends and terminal injection. Update PLAN.md, CHANGELOG.md and user-facing documentation with implemented behavior and measured limitations. Verify no premature TUI, CLI or protocol changes.
- [x] 4.3 Run cargo fmt --all -- --check, cargo clippy --locked --all-targets --all-features -- -D warnings, cargo test --locked --all-targets --all-features and openspec validate --all --strict --no-interactive. Verify task counts and resolve regressions.

## Workflow follow-up

- Sync all three deltas after review, archive the completed change and repeat strict validation.
