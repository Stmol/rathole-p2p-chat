# Tasks

## 1. Iroh trace and handshake attribution

- [x] 1.1 Add `tracing` and `tracing-subscriber` and create `src/tracing_log.rs`, which writes Iroh's events as JSON lines to `<application log>.trace.log` with the default filter `iroh::_events=debug,iroh=info,iroh_relay=warn,noq=warn`; verify with the unit tests in that module that a selected target is captured and an unselected one is not
- [x] 1.2 Support `RATHOLE_TRACE_FILTER` and verify that a valid value replaces the default and that an invalid value fails startup naming the value
- [x] 1.3 Initialize the trace in `application.rs` before the transport binds and print both diagnostic paths
- [x] 1.4 Record the transport-level remote address of a rejected inbound handshake in `incoming_connection_failed` and in the inbound-budget `connection_rejected`, so an unauthenticated connection can be attributed
- [x] 1.5 Document the trace file, its filter, and the signals to look for in `docs/diagnostics.md`, and mention the second file in `docs/development.md`; verify the documented `RATHOLE_LOG_FILE` example yields the documented trace path

## 2. Iroh upgrade

- [x] 2.1 Move the `iroh` dependency to 1.2.0, update `Cargo.lock`, and verify `cargo build --locked --all-targets` succeeds without source changes
- [x] 2.2 Verify that the API surface Rathole uses is unchanged against the 1.2.0 sources and record the result in `PLAN.md`; mark `docs/iroh-1.0.3-api-reference.md` as a historical snapshot
- [x] 2.3 Verify the full test suite passes unchanged on 1.2.0

## 3. Standby connection retention

- [x] 3.1 Add `STANDBY_CONNECTION_HOLD`, `MAX_STANDBY_CONNECTIONS_PER_PEER`, and the `standby_hold` configuration field, and verify the configuration default equals the production constant
- [x] 3.2 Add the standby set and hold deadline to the session actor, retain instead of draining when a direct path is still possible, and verify the retention predicate with a unit test over all three modes and all four selected-path kinds
- [x] 3.3 Release a candidate on a direct preferred path, on window expiry, on displacement, on connection loss, and on shutdown; verify the hold-then-release cycle with an integration test and verify the timer branch is reachable through the session select loop
- [x] 3.4 Keep inbound streams on standby working. Only the primary opens new outgoing streams.
- [x] 3.5 Verify that single-transport modes do not retain timed NAT candidates. Cover non-promotable inbound grace with `direct_only_superseded_connection_accepts_first_text_then_expires`.
- [x] 3.6 Log `peer_connection_standby` with `hold_ms` and `peer_connection_standby_released` with its reason; document both in `docs/diagnostics.md`
- [x] 3.7 Update `src/network/chat/README.md` and `docs/architecture.md` to describe the retention window and its limits, and add the `CHANGELOG.md` entry
- [x] 3.8 Share one standby slot across timed NAT retention and `peer_selection`. Verify direct-only retention beyond grace and peer-driven closure in `overlapping_dials_wait_for_the_peer_to_release_the_duplicate` and `delayed_dial_and_peer_redial_agree_after_inbound_grace`.
- [x] 3.9 Record `hold_kind=peer_selection` without a local duration. Keep `hold_ms` for timed NAT holds only.

## 4. Verification

- [x] 4.1 Run `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets --all-features -- -D warnings`, and `cargo test --locked --all-targets --all-features`; verify the suite reports no failures
- [x] 4.2 Two-peer acceptance: two clients in `auto` mode, one restarted after `ctrl+c`, with the trace enabled. Verify that both peers record a retained candidate, that the trace contains a NAT-traversal round, and that the first message after reconnection either is delivered or has an explaining trace entry. Record the outcome in `PLAN.md`
- [x] 4.3 Verify with the paired JSONL and trace files whether the 34-second relay stall from 2026-09-28 reproduces, and record the finding in `PLAN.md` before archiving this change
