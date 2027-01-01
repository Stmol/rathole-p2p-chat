# Tasks

## 1. Welcome and Profile

- [x] 1.1 Make private save and skip explicit. Reuse Publish profile for the eligible welcome continuation and for first publication, updates and renewal. Exercise successful and failed saves, skip, linked inspection, offline copy and cancellation through rendered keyboard tests with no new implicit effects.
- [x] 1.2 Explain how to choose an eligible public name index and a separate device destination, plus the direct ID alternative. Verify empty settings, unchecked independent choices, lookup disclosure, incomplete preparation, mixed results in both directions, retry timing and separate stop actions in Profile tests at regular and narrow sizes.
- [x] 1.3 Update the README walkthrough, relevant development guidance and Unreleased entry. Compare the documented actions with rendered labels and confirm there is no claim of index support, propagation, deletion or remote owner status.
- [x] 1.4 Refresh Profile when a lookup withdraws an existing name publication. Test both a newer signed profile and an unsafe observation, including the refusal path.
- [x] 1.5 Refuse cache-only replay when every previously approved name destination was disabled. Verify that changing relay eligibility cannot revive that approval and active recovery still works.

## 2. Add friend

- [x] 2.1 Preserve the validated input method through the existing offline preview. Test one f flow for names, addresses, npub and nprofile including zero extra hints. Verify exact recipients, no new disclosure before consent and unchanged refusal of unsafe input.
- [x] 2.2 Show how to try an ID or address on unavailable, unsupported, partial or empty name searches and how to proceed when devices are missing or expired. Exercise the result screens and a subsequent direct lookup without automatic fallback or permission changes.
- [x] 2.3 Point Add review to the optional private alias in Friend details. Test cancellation, comparison and approval without an alias, later edit and clearing after selecting a second friend, and reflow before confirmation. Update the README and Unreleased guidance to match the tested keys.

## 3. Contact labels and verification

- [x] 3.1 Carry the affected contact identity into TUI notices and confirmation props. Exercise background warnings, manual checks, address reassignment including reconciled writes, reconnect notices and pending actions across changes of selection and removal. Verify correct attribution and safe diagnostics even when the effect queue is full or closed.
- [x] 3.2 Use the existing label policy throughout the sidebar, conversation, details, notices and prompts. Check Unicode fitting, unread counts with and without a scrollbar, compact-only collisions, device-only fallback, alias precedence after a rename and complete keyboard access to the matching npub. Test direct components with typed props and TestBackend and update the README and Unreleased entry.
- [x] 3.3 Extend rendered privacy coverage for the changed screens at 120×26, 40×12 and below the configured minimum. Verify resize blocks unread confirmation, the intended account is copied and no generated full or shortened Iroh IDs reach terminal output or clipboard.
- [x] 3.4 Keep required dimensions visible on a 30×8 terminal, preserving the input guard.

## 4. Integration verification

- [x] 4.1 Exercise the connected journey with isolated development profiles and local services. Cover private startup, separate recipients, cancelled direct lookup, name selection and comparison, reciprocal approvals, chat, rename, alias, restart, index outage and stopping independent jobs. Record observed evidence and any gaps, distinguishing local checks from two-MacBook acceptance and public indexing.
- [x] 4.2 Review the diff for consent, stale results, identity leakage and terminal safety. Verify unchanged promised interfaces and run `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets --all-features -- -D warnings`, `cargo test --locked --all-targets --all-features` and `openspec validate --all --strict --no-interactive`.

## Workflow follow-up

- Sync all three deltas after stage 15, preserving its scenarios. Verify the main specs, archive the completed change and repeat strict validation.
- Report two-MacBook and public-service results only when separately exercised with appropriate access and permission.
