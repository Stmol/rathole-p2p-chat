# Tasks

## 1. Application and runtime

- [x] 1.1 Separate session endpoint mappings from public startup and device views. Verify grant-specific routing, stale events, legacy contacts and single-destination delivery in session tests. Update the identity boundary in docs/architecture.md.
- [x] 1.2 Retire manual endpoint persistence and generic peer copy effects together with their TUI producers. Exercise exact account and reviewed share payloads, refused copies and clipboard failures. Keep CLI and legacy loading tests passing.
- [x] 1.3 Project actionable failures at the interactive boundary, including bootstrap, runtime commands, recovery, queue failures and teardown. Inject transport identifiers into underlying failures and verify safe terminal output, retained technical diagnostics and direct-only guidance.

## 2. TUI

- [x] 2.1 Remove legacy add, identity and copy branches across input, actions, state, overlays, menus and footer. Exercise keyboard paths to Profile and Add friend and verify raw peer input grants nothing. Update README.md and CHANGELOG.md under Unreleased.
- [x] 2.2 Show roles and stable device labels in details, reviews and confirmations. Test independent contacts, identical aliases, mixed connection states, reordering and grant replacement. Confirm reconnect and removal affect only the reviewed device.
- [x] 2.3 Cover startup, chat, sidebar, details, Profile, discovery, settings, dialogs, help, status and errors with rendered normal and narrow layouts. Assert meaningful content and no generated full, wrapped or abbreviated fixture IDs. Preserve valid peer-shaped user text and terminal safety.

## 3. Independent verification

- [x] 3.1 Review the integrated changes against 05, 07, 08 and 09. Audit remaining identifier, error, clipboard and terminal output paths and verify no obsolete actions or bypasses survive. Record security findings and verify fixes.
- [x] 3.2 Run matrix steps 1–6 with isolated real clients on one Mac. Record observed terminal, clipboard, approval, restart and outage results separately from fixture setup and any unverified default services.
- [x] 3.3 Exercise step 7 with a third isolated profile. Verify unchanged endpoint across linking and restart through technical evidence, exact account stdout, one destination and durable withdrawal. Verify lost-receipt behavior deterministically. Record any missing live evidence and explicitly identify the unavailable second physical Mac.
- [x] 3.4 Run the three canonical Rust gates from docs/development.md and strict OpenSpec validation. Review the final diff and reconcile all recorded outcomes with the task list.

## Workflow follow-up

- Sync deltas after dependencies, archive the verified change and validate all specs strictly.
- Repeat the matrix on two physical Macs when available. A single-host run cannot establish this result.
