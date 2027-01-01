# Tasks

## 1. Profile-only reads and storage

- [x] 1.1 After stage 13, define the typed manual and background requests and outcomes. Reuse bounded kind 0 collection and signed profile selection. Assert the exact author and kind on loopback WebSockets, no hint, address or roster traffic and no dispatch below the evidence budget. Document the request boundary in the module.
- [x] 1.2 Commit merged evidence, eligible profile and scheduled result together. Reopen disposable SQLite stores after success, complete emptiness, partial coverage, conflicts, interrupted replies and write errors. Compare aliases, grant instances, bindings, roster conflicts, withdrawal history and predecessors. Test unsafe bodies and stale or missing names.
- [x] 1.3 Persist explicit consent and restrict it on live edits and startup. Exercise add, disable, remove, failed settings replacement, re-enable, Stop and restart. Verify no added operator or restored permission and unchanged independent publication approvals.

## 2. Chat runtime

- [x] 2.1 Route one-time previews and confirmations through the session. Exercise cancellation, replacement, rename, name removal, NIP-05 badge loss and explicit recheck with a live conversation. Confirm no device review, access changes or implicit daily consent.
- [x] 2.2 Drive one due contact at a time during chat. Verify the first eligible check, 24-hour wake without restart, one-hour retry, subsequent daily delay, storage pause and restart after empty and failed checks using controlled time and local sockets. Document wake and cancellation ownership in the runtime.
- [x] 2.3 Race active reads against foreground search, open friend and owner approvals, removal and regrant, policy replacement, Stop and shutdown. Assert no background writes during review, no obsolete completions and continued chat progress.

## 3. TUI and documentation

- [x] 3.1 Expose one-time name checks in friend details and separate initially disabled daily consent and Stop in Profile. Exercise keyboard actions and rendered narrow and full views for both roles, exact recipients, disclosure, stale results, next check, cancellation and unavailable policy. Verify device-only contacts lack the action.
- [x] 3.2 Update README.md, docs/architecture.md, docs/development.md and the Unreleased changelog. Compare the documented disclosure, status, retries and recovery with the running controls and actual schedule.

## 4. Integration verification

- [x] 4.1 Exercise opt-in, rename under an alias, failed or empty refresh, restart and Stop using isolated accounts and local relays. Review the final diff for disclosure, terminal safety, evidence loss, obsolete writes and changes to grants. Record results and limitations.
- [x] 4.2 Run the repository formatting, Clippy and test gates. Check the OpenSpec graph, task count and strict validation.

See [verification](verification.md) for runtime observations, review findings and test limits.
