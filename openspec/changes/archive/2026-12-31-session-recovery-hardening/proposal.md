# Session recovery hardening

## Why

The acceptance run for `primary-follows-transport-selection` on 2026-09-28 20:30–20:33 UTC failed: one of six messages was delivered, and the two clients disagreed about whether they were connected. Reading the paired JSONL logs and Iroh traces with the promotion fix in place produced four separate causes, three of them in this application.

- The per-attempt dial budget was ten seconds. On the relay paths in that run a handshake took six to ten seconds, so the budget aborted handshakes that were completing: the accepting side recorded `incoming_connection_failed: aborted by peer: ... the connection to be closed during the handshake` three times, once 112 ms before it accepted the connection. An aborted handshake leaves one client reporting `Connected` and the other reporting `Not connected`.
- A relay path can stay `selected` and `Available` while carrying nothing. The `15 s` no-selected-path rule cannot see that, because the transport still reports a selected path, and the delivery then waits for the full thirty-second delivery deadline before failing. Both peers stayed `Connected` for 34 seconds on a path that carried no message.
- A delivery that ends with an unknown outcome left its connection in place, so the next queued message was written into the same untrustworthy path. A message that was already admitted also failed immediately whenever the primary was momentarily absent, instead of waiting for the reconnect that was already scheduled.
- Relay flaps appeared only in the Iroh trace file. The application log had no record that the home relay was unavailable while its session reported `Connected`.

## What Changes

- The outbound dial budget depends on the transport plan: thirty seconds when the mode may use a relay, ten when it cannot. The budget exists to abandon an unreachable peer; it must never abort a handshake that is completing.
- A delivery in flight whose selected path carries no acknowledged progress fails as `PathStalled` instead of waiting for the delivery deadline: bytes sent on the path and not one byte received for the stall window is the whole verdict. Lost-packet growth is recorded for diagnosis and is deliberately not part of it, because relay connections that delivered successfully also lost packets.
- A failed delivery with an unknown outcome (`TimedOut`, `Transport(_)`, `PathStalled`) retires the live connection it used. The shared retirement routine also serves the stall detector and the separate session loss window defined in `primary-follows-transport-selection`. A missing selected path alone does not establish loss while the primary continues decoding qualifying frames.
- A message that was admitted but has not started its exchange stays queued while a reconnect is in flight or scheduled, and is delivered on the connection that attaches next; its own delivery deadline still bounds the wait.
- Home-relay health is observed through the endpoint's relay status, folded into an app-owned value, and logged as one `relay_health_changed` event per transition. A session records whether the relay was unhealthy during its current connection and reports it on `session_path_stalled`. A relay transition never retires or re-dials a connection by itself, because the public relays in this environment flap every 7–15 seconds and a transition proves nothing about the selected path.
- New diagnostics: `session_path_stalled`, `peer_connection_retired`, `relay_health_changed`, `relay_health_watch_stopped`, and the `PathStalled` delivery outcome.
- Unchanged: the wire protocol, contact and relay storage, the TUI, the externally visible connection states, the rule that a message with an unknown outcome is never re-sent, and the rule that `Connected` is a local handshake state and not a presence claim.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `nonblocking-direct-path-upgrade`: adds requirements that a dial budget fit the transport it uses, that a path carrying nothing is detected and retired during a delivery, that a connection with an unknown delivery outcome is not reused, that an admitted message survives a reconnect, and that relay health is observed without driving recovery.

## Impact

- `src/network/chat/session.rs`: one retirement routine for all three causes, a stall detector driven by selected-path counters, a relay-health receiver, and the dial-budget rule.
- `src/network/chat/mod.rs`, `src/network/chat/transport.rs`, `src/network/chat/path_diagnostics.rs`: new windows, the `PathStalled` error, the relay-health watch task, and a test-only stall seam.
- `src/network/chat/relay_health.rs`: new module owning the app-side relay-health value.
- Cost: one background task per endpoint watching relay status, and one path-counter sample per delivery.
- Behaviour a user can notice: a message sent while the session is reconnecting now waits for the reconnect instead of failing immediately, and a path that carries nothing is abandoned in ten seconds instead of thirty.
- No change to the wire protocol, stored documents, CLI, environment variables, or the TUI.
