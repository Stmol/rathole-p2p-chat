# Stage 16 verification

## Local journey

QA used two isolated development profiles in separate PTYs and two local WebSocket services. The services observed no discovery requests during private save or skip. One service accepted four signed kind 0 events, the other two signed kind 32187 events.

QA cancelled a direct npub lookup without granting access, compared a name result before approval and added the accounts in both directions. Two name changes exercised profile updates and private alias priority across restart. Bob disabled Search on both relays. A deliberate name search against an HTTP 503 response showed the unavailable source and the direct lookup alternative without contacting the other service.

Two failed publication attempts exposed separate retry times. Alice stopped each job and then stopped daily checks. No reconnection was seen in the 10.5 seconds before a manual request. After restart Alice had no publication targets or daily check records. Both accounts retained their previous chat permissions.

Repeat QA confirmed that the full npub was accessible with PgDn at 40×12. The manual name check identified Борис and then showed the private alias Local B after a rename and when both services returned HTTP 503. At 30×8, the required 40×12 dimensions were visible and Enter had no effect. No complete generated Iroh ID or its first or last eight characters appeared in the 72 captured frames. Automated tests checked the clipboard target and the contact shown on queue rejection for removal and reconnect requests.

## Scope of the evidence

The PTYs had no LAN access and multicast discovery excluded loopback. All five separate local QUIC chat tests passed. No live chat between the PTYs, two-MacBook deployment, external publication, public index replication or system clipboard integration was verified. Stage 15 exercised read-only public index queries separately.

## Review and repository checks

Review identified stale publication status after self lookup, cache-only replay after withdrawal, missing result attribution, a misleading second-friend alias hint, label collisions under unread counts and cropped resize guidance. Regression checks cover these conditions. Completed lookups carry the contact number or retain the initiating request's contact. A result resolves the current label only for that contact. Names and raw submitted identifiers stay out of request diagnostics. Existing input validation, independent destination approval, comparison and resize guards remain in force. No CLI, environment, contacts document or wire format changed.

Both independent follow-up reviews confirmed the fixes, including contact attribution on a full or closed effect queue. Neither reported remaining findings.

The following checks passed after the fixes.

- `cargo fmt --all -- --check`
- `cargo clippy --locked --all-targets --all-features -- -D warnings`
- `cargo test --locked --all-targets --all-features` with 554 passing tests
- `openspec validate --all --strict --no-interactive` with 13 passing items
- `git diff --check`
