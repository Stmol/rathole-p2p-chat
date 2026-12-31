# Tasks

## 1. Approval and storage

- [x] 1.1 Extend the verified lookup review with an owned, single-use decision and permission differences. Test trusted key pinning, independent name confirmation, self and foreign ownership, ambiguous conversion, duplicate approval and locally removed grants. Preserve both CLI checks and stderr warnings.
- [x] 1.2 Recheck policy, evidence, consent, snapshot, grant instances and import window at commit. Test cancellation, changed history, replaced grants and expiry between review and save with unchanged permissions. Document review lifetime in module contracts.
- [x] 1.3 Commit approval or confirmed conversion and any reviewed address together through the locked writer. Exercise rollback, uncertain commit, reopen, replay and withdrawal of the converted device. Verify no independent permission survives and document reconciliation in docs/architecture.md.

## 2. Application and runtime

- [x] 2.1 Integrate typed friend effects and results with the final 05–07 session interfaces. Exercise bounded loopback searches, privacy previews, hint consent, cancellation, stale completions, policy edits, concurrent Profile work and shutdown. Verify live chat stays responsive and search never publishes.
- [x] 2.2 Separate pinned device refresh from address rechecks. Test timeout, matching recovery, reassignment notification, restart and zero queries for the replacement key with controlled HTTPS and relay fixtures. Document transient verification in docs/development.md.
- [x] 2.3 Reconcile approved, linked, renamed and removed contacts with live admission and session state. Verify continuous and retired grants, cleanup failure during reconnect, delayed events and no resend on uncertain delivery. Check friend clipboard targeting, cancellation and write failures.

## 3. TUI

- [x] 3.1 Expose Add friend from empty and populated lists, masked keyboard and paste entry, destination review, cancellation and differentiated source outcomes. Test all three identifier forms, malformed and secret input, extra hints and unavailable discovery without losing chat focus or drafts.
- [x] 3.2 Render full-key comparison, exact permission changes, restoration warnings and distinct Add, Link and update decisions. Verify one entry for npub and nprofile, blocked unconfirmed NIP-05, stale review replacement and expiry. Exercise typed props with TestBackend at normal, narrow and resize-prompt widths.
- [x] 3.3 Integrate friend rows and details, alias editing and clearing, copy, refresh, reassignment alerts and confirmed removal. Test label precedence, safe text, device-only fallback, unread counts and cancellation. Document the workflow and local-only permissions in README.md and record visible changes under Unreleased in CHANGELOG.md.

## 4. Integration and review

- [x] 4.1 Exercise mutual approval with isolated profiles and local services, including a live device-only upgrade. Verify selection, draft, pending send, transcript and unread continuity, one conversation, bidirectional chat through discovery outage and durable decisions after restart. Record results in PLAN.md.
- [x] 4.2 Review the diff for unwanted disclosure, terminal controls, stale consent and unchanged compatibility surfaces. Run cargo fmt --all -- --check, cargo clippy --locked --all-targets --all-features -- -D warnings, cargo test --locked --all-targets --all-features and openspec validate --all --strict --no-interactive. Verify task counts and resolve regressions.

## Workflow follow-up

- After dependency sync and review, sync all three deltas, verify retained scenarios, archive and repeat strict validation.
