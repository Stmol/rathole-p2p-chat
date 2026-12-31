# Tasks

## 1. Storage and settings

- [x] 1.1 Construct targeted edits from validated settings with existing Iroh and Nostr validators. Verify ordering, provenance, both built-in revisions, empty lists, disabled rows, duplicate rejection and the Nostr limit across mixed saves and reopen.
- [x] 1.2 Preserve the existing withdrawal-before-replacement path and expose verified withdrawal separately from file outcomes. Inject restriction failure, pre-replacement failure and parent sync faults. Reopen SQLite and TOML to compare actual decisions and document recovery in docs/development.md.

## 2. Application and runtime

- [x] 2.1 Route typed, versioned edits through SessionRuntime and share the discovery save operation with standalone callers using the same profile guard. Test interleaved writes, stale file refusal, obsolete row identity after re-add and shared blocking. Document ownership in docs/architecture.md.
- [x] 2.2 Verify the Iroh branch with a changed Nostr policy, saved and temporary modes, both last-relay constraints, bind failure, exact rollback, failed restore and post-swap shutdown warning. Verify Nostr edits keep the live endpoint and existing chat intact.
- [x] 2.3 Invalidate affected lookup, refresh, share and publication work and update previews using the current Profile and discovery interfaces from 06–08. Exercise delayed results, changed and restored policy, stale confirmations, linked role, unavailable settings and empty search. Verify no unintended destination, approval, binding or clipboard write.
- [x] 2.4 Reconcile cancellation, durable status and retry scheduling on all edit outcomes. With controlled time and loopback submissions verify removal mid-flight, late acknowledgement, independent surviving targets and no consent revival after write failure, re-add or restart.

## 3. TUI

- [x] 3.1 Extend Relays with keyboard-accessible Iroh and Nostr sections. Test navigation, add, toggle, user removal, independent flags, empty lists, cancellation and focus restoration with typed props and TestBackend. Cover normal, narrow and resize-prompt layouts.
- [x] 3.2 Guard typed and pasted drafts and project safe row labels and errors. Test credentials, terminal controls, path and query tokens and same-origin rows. Inspect rendered text, debug output and diagnostic logs for disclosure.
- [x] 3.3 Render applied settings, current and saved mode, override source, LAN warning, disclosure, withdrawal, errors and blocked state. Verify no hidden confirmation or optimistic success. Document controls and privacy in README.md and record user-visible changes under Unreleased in CHANGELOG.md.

## 4. Integration and review

- [x] 4.1 Exercise mixed edits on disposable development profiles with local relays, restart with and without overrides and simulate failed network replacement. Compare saved settings, live chat, preview and publication state. Record evidence in PLAN.md without public writes.
- [x] 4.2 Review the diff for stale authority, disclosure and unchanged compatibility surfaces. Run cargo fmt --all -- --check, cargo clippy --locked --all-targets --all-features -- -D warnings, cargo test --locked --all-targets --all-features and openspec validate --all --strict --no-interactive. Verify task counts and resolve regressions.

## Workflow follow-up

- Sync both deltas after review, preserve related scenarios from 01 and 06–08, archive and repeat strict validation.
