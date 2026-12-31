# Tasks

## 1. Follow the transport's selection

- [x] 1.1 Add a selected-path predicate for one connection and verify it with the promotion unit test that a connection reporting no selected path is distinguishable from one that reports a relay, custom, or direct path
- [x] 1.2 Replace the id-only preference as the runtime rule: on any path change from any session connection, promote the retained candidate that owns the selected path when the primary owns none; verify with a unit test over the promotion rule, including the inconsistent "more than one selected" case
- [x] 1.3 Verify that a stable simultaneous-dial pair records no promotion, with a regression test that repeats the stable case
- [x] 1.4 Record the promotion in the JSONL log with both connection identifiers, the direction, and the reason, and document it in `docs/diagnostics.md`
- [x] 1.5 Verify that promotion preserves the external state, the session duration, and an in-flight delivery, by asserting `Connected` and delivering a message after a promotion

## 2. Replace a lost primary with a live candidate

- [x] 2.1 Promote a live candidate when the primary closes instead of publishing a disconnected state; verify the contact stays `Connected` and a message is delivered over the promoted connection, using a test-only hook that closes the primary through the transport's real close path
- [x] 2.2 Keep the existing disconnected-and-retry behaviour when no candidate is usable, and verify it is unchanged

## 3. Bound the absence of both path selection and primary progress

- [x] 3.1 Add the periodic re-evaluation of selected paths to the session loop, with the period as configuration; verify the tick cannot move its period when the control channel is busy
- [x] 3.2 On expiry of the loss window cancel the affected exchange through the transport-error path, report `Not connected`, schedule recovery and record `session_path_lost`. Verify that the exact threshold does not fire early.
- [x] 3.3 Restart the window when a connection becomes the primary, so a new primary has the full window to be selected; verify with an assertion that the timer is refreshed on promotion and on primary attach
- [x] 3.4 Sample decoded incoming ACK, PATH_ACK, STREAM and PING counts on every primary assignment and refresh the window on growth or selection on the primary or standby. Verify counter isolation across promotion and rejection of raw UDP growth as evidence.
- [x] 3.5 Check idle keepalives, message exchange without visible selection and genuine loss after restart. Verify unknown path diagnostics, the original deadline and the application receipt requirement. Record the results in `PLAN.md` §18.

## 4. Timed NAT retention follows the primary's path

- [x] 4.1 Replace the two-way retention decision with one rule returning the window and its diagnostic kind; verify with a unit test across all three modes, all four selected-path kinds, and both windows
- [x] 4.2 Never release a candidate younger than the grace window as redundant; verify with a test that asserts the candidate is still held before the grace elapses and released after the hold window
- [x] 4.3 Record `hold_kind` on the retention event and document it

## 5. Explicit reconnect retires a live primary

- [x] 5.1 Retire the primary and release standby on explicit reconnect. Verify a fresh attempt and subsequent delivery when idle, and reuse of a pending dial when one already exists.
- [x] 5.2 Update the request documentation so it no longer claims the request is ignored while a primary exists

## 6. Documentation and verification

- [x] 6.1 Update `src/network/chat/README.md` with the promotion, loss, and window rules, and add the windows to the bounds list
- [x] 6.2 Update `docs/architecture.md` and `docs/diagnostics.md`, including the observed relay-connection-loss pattern and the stale-candidate pattern from the paired run
- [x] 6.3 Add the `CHANGELOG.md` entries and record the outcome in `PLAN.md` §15
- [x] 6.4 Run `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets --all-features -- -D warnings`, and `cargo test --locked --all-targets --all-features`; verify no failures
- [x] 6.5 Two-peer acceptance in `auto` mode with the trace enabled: repeat the restart scenario and verify that the surviving peer promotes the restarted peer's connection within the health-tick period, that no `peer_session_state_changed` precedes the promotion, and that the first message after the restart is delivered. Record the outcome in `PLAN.md`
  - Run on 2026-09-28 20:30–20:33 UTC failed: the first message after the restart was not delivered. Promotion itself worked once (`reason = primary_closed` at 20:31:10.709) but the promoted connection was an equally dead relay path; every connection in the run was a relay path, no direct path formed, and both peers stayed `Connected` on a path that carried nothing for 34 seconds. Root causes and the follow-up plan are in `PLAN.md` §16.
  - On 2026-12-30 both ID orders passed alternating abrupt restarts. Four promotions followed authorization within 0–1 ms. The two traces cover 40 messages and 40 receipts. See `PLAN.md` §17.
- [x] 6.6 Two-peer acceptance in `direct-only` mode to confirm that nothing in the retention path is required for a same-network pair, and record the outcome
  - Two independent profiles on one Mac exchanged 16 messages each run twice over direct IP without standby. Other runs timed out before connection. This covers the retention rule only. Cross-device reachability and reliability through local UDP filtering are still unverified.

## 7. Opposite-dial regression coverage

- [x] 7.1 Remove TLS-order promotion. Exercise both peer decisions after local grace in `delayed_dial_and_peer_redial_agree_after_inbound_grace` and `overlapping_dials_wait_for_the_peer_to_release_the_duplicate`. Check continued delivery and a single dial on the waiting peer.
- [x] 7.2 Cover fresh inbound replacement with `later_inbound_dial_supersedes_a_preferred_outbound_without_disconnecting`. Check inbound grace and zero promotable old connections in `direct_only_superseded_connection_accepts_first_text_then_expires`.
- [x] 7.3 Exercise primary loss during delivery in `closing_primary_during_an_exchange_preserves_the_other_dial`. Check that the first exchange fails without replay and that the next message succeeds without a new dial.

The paired runs in section 6 describe the revisions tested at the time. The later overlap tests use loopback and do not establish third-party peer behavior.
