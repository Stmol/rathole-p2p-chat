# Tasks

## 1. Dial budget per transport

- [x] 1.1 Add a relay dial budget and select the budget from the transport plan in one pure rule; verify with a unit test that the relay-capable plan takes the longer budget and that both defaults are the shipped constants
- [x] 1.2 Document the invariant the budgets serve: the local timeout abandons an unreachable peer and must never abort a handshake that is completing

## 2. Stall detection and one retirement routine

- [x] 2.1 Add the selected-path counter snapshot (bytes sent, bytes received, packets lost) read from one place, so the path diagnostics and the stall detector cannot disagree about the counters
- [x] 2.2 Add the stall window as configuration and the pure verdict function; verify with a unit test that a slow path carrying acknowledgements is never stalled, that nothing sent is not evidence, and that the window cannot fire early
- [x] 2.3 Sample the baseline when a delivery is spawned on a specific connection and evaluate the verdict on the existing health tick, at most once per delivery
- [x] 2.4 Fail the delivery with a distinct stalled-path outcome and retire its connection. If it is primary, report `Not connected` and start recovery. Share the retirement routine with unknown outcomes and expiry of the independent session loss window.
- [x] 2.5 Record `session_path_stalled` with the measured growth and whether the relay was unhealthy, and note in the documentation that an asymmetric path which drops only this endpoint's traffic is not detected by counters and is retired at its deadline instead

## 3. Do not reuse a connection with an unknown delivery outcome

- [x] 3.1 Classify delivery failures exhaustively: a timeout, a transport failure, and a stalled path retire the connection; a protocol rejection, a protocol violation, a validation failure, a full queue, a shutdown, and a not-connected peer do not
- [x] 3.2 Retire the connection after the failed delivery is settled, so the user-visible outcome stays the failure that actually happened, and record `peer_connection_retired` with the reason
- [x] 3.3 Keep an admitted message queued while a reconnect is in flight or scheduled, bounded by its delivery deadline, and fail it as not connected only when no recovery is pending
- [x] 3.4 Verify with an integration test that the stalled delivery fails as stalled, that the queued message is delivered on a different connection, and that the retired connection is not reused

## 4. Relay health observation

- [x] 4.1 Add the app-owned relay health value and its folding rule; verify with unit tests that an empty report is not applicable, that a disconnected relay is reported with its error, and that recovery returns to connected
- [x] 4.2 Run one watcher per endpoint, publish transitions through a watch channel, log one `relay_health_changed` per transition, and abort the watcher on shutdown
- [x] 4.3 Publish nothing while a relay-capable endpoint has not selected a home relay yet, so relay health is never misreported as unavailable and the watch does not end before it sees a relay
- [x] 4.4 Let a session record whether the relay was unhealthy during its current connection and report it on a stalled path, and document that a relay transition never retires or re-dials a connection

## 5. Verification

- [x] 5.1 Update `src/network/chat/README.md`, `docs/architecture.md`, `docs/diagnostics.md`, `CHANGELOG.md`, and the openspec change; record the outcome and the deviations in `PLAN.md` §16
- [x] 5.2 Run `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets --all-features -- -D warnings`, and `cargo test --locked --all-targets --all-features`; verify no failures
- [x] 5.3 Two-peer acceptance with a self-hosted relay or in direct-only mode, with the trace enabled and a run of at least three minutes: verify that a message sent during a relay flap either arrives or fails within the stall window rather than the delivery deadline, that a retirement is followed by delivery on the new connection, and that `relay_health_changed` appears in the application log when the relay flaps. Record the outcome in `PLAN.md`
