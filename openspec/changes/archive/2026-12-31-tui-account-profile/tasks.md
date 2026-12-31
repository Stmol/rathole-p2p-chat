# Tasks

## 1. Storage

- [x] 1.1 Reconcile the final Change 06 schema and publication contracts with this design. Extend the verified snapshot and serialized edit path with an optional local name. Test exact Unicode round trips, boundaries, corrupt text, pending role rejection and stale edits without changing other decisions.
- [x] 1.2 Install SQLite v4 and upgrade verified v3 under both locks. Exercise fresh creation, legacy adoption including interrupted candidates, older upgrades, uncertain commits and malformed sources. Compare all prior decisions including publication history after reopening. Document recovery and older client incompatibility in docs/development.md.

## 2. Runtime

- [x] 2.1 Connect the session's locked repository to typed Profile intents and public results. Verify startup, save failures, stale responses, linked role restrictions and blocked pending bootstrap. Document writer, signer and cancellation ownership in docs/architecture.md.
- [x] 2.2 Route bare npub and approved SharePreview through the shared clipboard path. Verify offline defaults, exact decoded export with controlled DNS, private and token-bearing exclusions, changed selection, cancellation and clipboard failure using a test clipboard.
- [x] 2.3 Integrate single-use publication review and stop through Change 06. Verify the approved bytes at loopback relays, rejection after role, event, time or policy changes, cancellation without dispatch, linked refusal and signing authority disposal. Document renewal preparation and consent scope.
- [x] 2.4 Drive due submissions and renewal status during chat and on restart. With controlled time and loopback relays exercise partial results, interrupted one-shot attempts, opted-in transient retries, exhaustion, opt-out, superseding withdrawals, late OK and expiry. Verify chat sends once and receives while discovery stalls and shutdown stays bounded.

## 3. TUI

- [x] 3.1 Add Welcome and Profile navigation, name entry and role-aware controls. Test keyboard and paste handling, skip, save, focus and draft restoration, linked explanations and empty lists. Exercise direct components with typed props and TestBackend at normal, narrow and resize-prompt widths.
- [x] 3.2 Implement Copy Nostr ID and Share profile with independent hint review. Verify full preview visibility, bare defaults on reopen, safe errors and no copy on stale approval. Document local name and sharing privacy in the user guide.
- [x] 3.3 Add primary disclosure, target and retry choices, confirmation, per-relay status, Refresh publication and Stop publication. Verify no hidden confirmation, no eligible targets, renewal reminders, expiry and linked restrictions. Document disclosure, scheduling and remote retention in README.md and record user-visible changes under Unreleased.

## 4. Integration and review

- [x] 4.1 Exercise disposable development profiles through private first launch, restart, sharing, local-only publication, cancellation, renewal and linked startup. Check traffic and clipboard values, including zero discovery on clean private startup. Use no public writes. Record results in PLAN.md.
- [x] 4.2 Review the diff for unwanted disclosure, terminal controls, stale consent, raw transport identifiers in new flows and unchanged CLI, environment and wire contracts. Run cargo fmt --all -- --check, cargo clippy --locked --all-targets --all-features -- -D warnings, cargo test --locked --all-targets --all-features and openspec validate --all --strict --no-interactive. Check task counts and resolve regressions.

## Workflow follow-up

- After Change 06 sync and completed review, sync all three deltas, verify retained scenarios, archive this change and repeat strict validation.
