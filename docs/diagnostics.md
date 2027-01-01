# Chat Diagnostics

Use this runbook when investigating a live chat problem, especially when a message is visible on the remote client but the sender does not reach `Delivered`.

## Log files

Interactive startup omits paths because directory and file names can disclose device identifiers. For a direct launch without an override, find the newest `logs/rathole-*.jsonl` in the [profile data directory](development.md#profile-migration-and-recovery). The repository shortcuts put timestamped files under `target/debug/rathole-logs/`. Treat both logs as technical diagnostics containing endpoint identifiers.

Set `RATHOLE_LOG_FILE` to make paired runs easy to identify:

```sh
RATHOLE_LOG_FILE=/tmp/rathole-client-a.jsonl cargo run
RATHOLE_LOG_FILE=/tmp/rathole-client-b.jsonl cargo run
```

For a relay-only comparison, set `RATHOLE_IROH_PATH_MODE=relay-only` or use:

```sh
just run-relay
```

For a direct-only comparison, set `RATHOLE_IROH_PATH_MODE=direct-only` or use:

```sh
just run-direct
```

The default path mode is `auto`. An invalid value stops startup with an explicit error. The mode can also be changed while running from the Relays tab; that change rebuilds the endpoint, so it appears in the log as a transport rebuild rather than a restart. The configured path mode is a diagnostic input, not proof of the path Iroh actually selected.

The three modes are not equivalent:

- `auto` — relays plus direct IP; Iroh picks and may migrate between them;
- `relay-only` — direct IP transports are removed, so hole punching is impossible;
- `direct-only` disables relays and announces the public peer ID, local addresses and UDP port to the multicast LAN via mDNS. Other devices on that network can see the announcement.

Run both clients in the same mode unless the difference between modes is itself the subject of the investigation.

For a direct-only timeout, distinguish a missing address from a blocked handshake. The filter `iroh::_events=debug,iroh::socket=trace,iroh_mdns_address_lookup=debug,noq_udp=debug` shows lookup results and datagrams. Compare the discovered port with the other process's IPv4 bind. A transmit queued for a mapped endpoint does not establish that UDP reached the network. On macOS, compare the affected processes' socket counters and any pending network-filter decisions. Keep trace files private because they contain network addresses. For relay fallback, press `2`, `x`, then Enter to select Auto on each client outside insert mode. Use `1` to return to Contacts.

### macOS incoming connection prompts

For a reproducible LAN check run `RATHOLE_IROH_PATH_MODE=direct-only just dev`
or `just run-direct` with the [intended storage profile](development.md#signed-development-launch-on-macos).
Both use the same signed path. Check for pending incoming connection prompts,
including earlier builds and separate test executables. Verify the app before
granting access. [Apple documents](https://support.apple.com/en-sg/guide/mac-help/mh34041/27/mac/27)
what happens while a decision is pending.

Run these read-only checks from a normal terminal. A sandbox can give a
different global state. An entry in the app list or `--getappblocked` alone
cannot establish the verdict for a particular flow.

```sh
codesign --verify --strict --verbose=2 target/debug/signed/rathole
/usr/libexec/ApplicationFirewall/socketfilterfw --getglobalstate
/usr/bin/log show --style compact --info --last 10m --predicate 'process == "socketfilterfw" AND eventMessage CONTAINS[c] "rathole"'
```

Match the time, process ID and signing identifier to the failed attempt.
`Enqueuing new inbound flow` and `Prompting for a filtering decision` can
precede a long wait. Look for a subsequent `Allowing app` or
`KNOWN APP FLOW` returning verdict `1`, then confirm actual receives and
receipts. Log wording and redaction depend on the OS version. A timeout by
itself does not identify a filter. Keep network settings constant between
the failed attempt and the signed retry.

Relay edit events omit the supplied URL even when the command queue is full. Relay settings and selected path addresses are public. Keep credentials and tokens out of paths as well as authority and query components. A relay configuration error identifies the affected row without echoing the submitted URL.

## Recovery events

Connection recovery is expected behaviour, not a failure, so a healthy run contains retry events:

- `connection_dial_started` / `connection_dial_finished` (`status = error`) — one attempt and its outcome;
- `connection_dial_timed_out` records whether the budget expired waiting for an outbound slot or in the connection attempt itself.
- `dial_retry_scheduled` — the next attempt was scheduled, with `attempt` and `backoff_ms`;
- `transport_ready_wait_finished` — the bounded wait for relay readiness before a session's first attempt, with `status = ready` or `timeout`;
- `peer_connection_lost` — the working connection closed, which itself schedules a retry;
- `transport_rebuild_requested` / `transport_rebuild_completed` — the transport mode or relay set changed and the endpoint was rebuilt.

For simultaneous dials, inspect which client controls release of the duplicate.

- `peer_connection_standby` with `hold_kind = peer_selection` means the higher endpoint ID is waiting for its peer to close one of two opposite dials. This is possible in all modes and has no local `hold_ms`.
- Auto also has timed NAT candidates with `hold_ms` and `hold_kind` set to `hold` while the primary is indirect or `grace` when it reports a direct path.
- `peer_connection_standby_released` records expiry, direct path selection, displacement, peer redial, manual reconnect or the reason for retirement. A remote close can produce `peer_connection_lost` while the primary continues to work.
- `peer_connection_inbound_grace` records a superseded connection that can only accept incoming streams for a bounded window. It cannot be promoted, including after a fresh peer redial.

Promotion and loss add:

- `peer_connection_promoted` records the new primary's `connection_id`, `direction` and `reason`, plus `previous_connection_id` if the old primary was still attached. A path change gives `path_selected`, a close with a live candidate gives `primary_closed`. A new authorized inbound attempt after attachment gives `peer_redial`. The contact stays `Connected` and its session duration is preserved.
- `peer_connection_promotion_ambiguous` records a tie between candidates eligible for promotion. The current standby limit is one. A primary and a standby reporting the same selected route is normal and does not trigger a promotion.
- `session_path_lost` means the session saw neither a selected path nor growth in decoded ACK, PATH_ACK, PING or STREAM frames on the primary for the configured window (`since_ms`, `reason = no_selected_path`). A working connection can show `unknown` after a change of UDP port. Transport acknowledgements never establish message delivery.

Retiring an untrustworthy connection and observing relay health add:

- `session_path_stalled` — the connection's selected path carried no acknowledged progress during a delivery: bytes were sent on it and not one byte was received for the stall window. Recorded with `connection_id`, `elapsed_ms`, `udp_tx_growth`, `udp_rx_growth`, `lost_packets_growth`, `relay_unhealthy`, and `reason = no_acknowledged_progress`. The delivery fails as `PathStalled` and the connection is retired. Lost-packet growth is recorded for diagnosis and is deliberately not part of the verdict: relay connections that delivered successfully also recorded four to five lost packets. An asymmetric path that drops only this endpoint's traffic keeps the receive counter growing and is not detected here; such a delivery ends at its deadline and is retired then.
- `peer_connection_retired` — a delivery ended with an unknown outcome, so the connection it used is not reused: `reason` = `delivery_timed_out`, `delivery_transport_failed`, or `delivery_path_stalled`. The next queued message opens its stream on the connection that attaches next.
- `relay_health_changed` records observed home-relay transitions, with `status` = `connected`, `disconnected`, or `disabled`, the number of reporting relays and any `last_error`. Each connection records the outage count and disconnected flag at attachment. A stall reports `relay_unhealthy` if an outage was in progress at attachment or another was observed since then. The flag is scoped to the exchange connection and cannot establish the cause of the stall.
- `relay_health_watch_stopped` — the relay-status watcher ended because the endpoint's watchable was dropped; this belongs to shutdown, not to a relay failure.

Retirement is deliberately narrower than "any failed delivery": only a timeout, a transport failure, and a stalled path retire a connection. A protocol rejection, a validation failure, a full queue, a shut-down transport, and a not-connected peer leave the connection alone, because re-dialing on a deterministic answer would loop.

The per-attempt dial budget is `relay_dial_timeout` (thirty seconds in production) for a mode that may use a relay and `dial_timeout` (ten seconds) for one that cannot, so `connection_dial_timed_out` after ten seconds means a mode without relays. When one side's dial gives up and the other side's handshake was completing, the side that was accepting records `incoming_connection_failed` with `aborted by peer: ... closed during the handshake` while the side that gave up records the timeout — the two clients then disagree about whether they are connected until the next attempt.

During restart, promotion is possible only if a usable candidate survives. A clean shutdown can close both connections. In that case expect a disconnect, a fresh handshake and a new connection. Check the first message after recovery by ID on both clients.

The stall window compares counters on the same connection and path ID. A changed or missing path, idle sample or received bytes restart the window. At the two-second sampling interval a ten-second stall normally appears after ten to twelve seconds. `message_delivery_settled` reports `unconfirmed` when a receipt is missing or invalid. A sender timeout alone does not establish that the receiver missed the text. Compare `message_delivery_started` and `receipt_received` on the sender's monotonic clock for receipt latency. The separate `rtt_ms` field is a transport estimate.

An unknown contact can receive a protocol rejection. `rejection_failed` records an unsuccessful or timed-out reply. `contact_cleanup_failed` means revocation already took effect but a previous session could not shut down cleanly.

A run in which `dial_retry_scheduled` repeats indefinitely with a growing `backoff_ms` means the peer was never reachable, not that recovery failed. Check whether the two clients share a transport mode that can reach each other at all.

## Iroh trace file

The application JSONL log records Rathole's own events. Iroh's internal `tracing` events — path lifecycle, NAT-traversal rounds, connection setup, relay status, and relay throttling notices — are written to a second file, created at the same time:

```text
<application log>.trace.log
```

With `RATHOLE_LOG_FILE=/tmp/rathole-client-a.jsonl` the trace is `/tmp/rathole-client-a.trace.log`. Choose a fresh pair of file names on each launch. The trace is one JSON object per line, so the same `jq` recipes work on it.

The captured targets and levels default to:

```text
iroh::_events=debug,iroh=info,iroh_relay=warn,noq=warn
```

`RATHOLE_TRACE_FILTER` replaces that value using the same `target=level` syntax, for example `RATHOLE_TRACE_FILTER=iroh=debug,noq=debug`. Only an absent variable selects the default. Invalid syntax and invalid Unicode both stop startup. The interactive error names the variable and omits the supplied value. The application log may already exist when validation fails.

What to look for when a session is `Connected` but messages do not arrive:

| Trace signal | Meaning |
|---|---|
| `iroh::_events::qnt::init` | a NAT-traversal round started, with the local and remote candidate addresses; its absence means Iroh never attempted a direct path for this connection |
| `iroh::_events::path::open` / `selected` / `abandoned` | which paths Iroh established, which one it uses for data, and which it gave up on |
| `iroh::_events::relay::connected` / `home_changed` | relay connectivity and home-relay changes |
| relay rate-limit warning | the relay is throttling this endpoint's outbound relay traffic; the notice exists in Iroh 1.1.0 and newer, and the mechanism is documented at <https://docs.iroh.computer/relays/rate-limiting> |
| `noq` warnings | QUIC-level errors that explain a stalled or abandoned path |

A path-selection claim is only as good as the snapshot behind it: `path_kind` in the JSONL log is the path Iroh currently prefers, not proof that it carries data. The trace is what shows whether a direct path was ever attempted and what happened to it.

### Observed field evidence: a selected relay path that carried nothing

A paired run on 2026-09-28 (two `auto` peers, one restarted after `ctrl+c`) showed a session that looked healthy and delivered nothing for 34 seconds:

- the sender logged `stream_opened` and `text_frame_written` on `path_kind = relay` with `rtt_ms = 117` at 16:55:00.267;
- the receiver logged its first `inbound_stream_accepted` for that stream only at 16:55:34.485, and the stream frame and the sender's later reset arrived within the same millisecond;
- the sender's `message_delivery_timed_out` fired at 16:55:30.269, before that, so the message failed;
- the direct path was recorded on both peers at 16:55:34.7 — 39.9 seconds after the session connected. In an earlier session between the same peers the client role was reversed and the direct path appeared after 2.4 seconds;
- the receiver logged 12 inbound QUIC handshakes it could not authenticate between 16:54:59.94 and 16:55:03.95, with no peer identity attached.

Two of those events were unactionable from the JSONL log alone: Iroh's path and NAT-traversal attempts were invisible, and `incoming_connection_failed` carried neither address nor peer. The trace file and the `remote_addr` field exist so the next run of this scenario is attributable.

### Observed pattern: a lost relay connection stalls the relay path

The same peers were run again on 2026-09-28 at 19:45 with the trace enabled, still in `auto` mode, and the cause of the stall became visible:

- the sender wrote the frame on the relay path at 19:45:56.319 and the receiver saw the stream only at 19:46:10.440 — 14.1 seconds;
- both peers logged `Lost connection to relay server: Ping timeout` from `iroh::socket::transports::relay::actor` at 19:46:06.99 and 19:46:07.01, then reconnected 211 ms later;
- the frame arrived three seconds after that reconnect, and the direct path appeared in the same second (19:46:10.58 / 19:46:10.64) with an RTT of 11 ms.

The stall was therefore a relay outage, not Iroh holding data and not relay rate limiting (no rate-limit warning appeared). Over two minutes the same run logged eleven such losses with the home relay flapping between `euc1-1`, `use1-1`, and `aps1-1`. When relay paths stall, look for `Lost connection to relay server` in the trace before blaming the application.

### Observed pattern: stale NAT candidates after a peer restart

After the restarted peer came back with a new local port and a new discovered address, the peer that stayed up kept probing the *old* addresses: its `iroh::_events::qnt::init` rounds still listed the previous port, while the restarted peer reported `remote_candidates: {}`. No direct path could form, and the session stayed on the relay. Compare `remote_candidates` in `qnt::init` with the `direct_addrs` of the peer in its own trace: a mismatch means Iroh is still working from a stale address record, which the application cannot correct.

### Observed pattern: the session follows the transport instead of the peer's last known state

The peer that stayed up kept its old connection as primary for 51 seconds after the other side restarted. The old relay path was still marked available. Both connections can report the same route. Look for `connection_authorized` followed by `peer_connection_promoted` with `reason = peer_redial` and no intervening disconnect. The other client can record `peer_selection` and later `primary_closed`. Verify message IDs, receipts and session transitions again after the ten-second grace and fifteen-second loss windows. Both clients closing each other's primary at expiry indicates disagreement over the winning connection.

### Observed pattern: a local dial timeout aborts a handshake that is completing

The same peers were run again on 2026-09-28 at 20:30 with a restarted client, and two failures were visible together:

- every connection in the run was a relay path; no direct path was ever opened, although `iroh::_events::qnt::init` exchanged candidates every 5–8 seconds (`remote_candidates` was non-empty after the first round);
- the peer logged `incoming_connection_failed` with `aborted by peer: … the connection to be closed during the handshake` three times (20:30:34.995, 20:32:34.626, 20:32:53.593). Each one is this application's own 10-second dial budget giving up: in the third case the local `connection_dial_timed_out` fired at 20:32:53.589 and the peer accepted the inbound connection at 20:32:53.701 — 112 ms later;
- an accepted connection is visible on one side before the other side has finished its own dial, so the two clients can show `Connected` and `Not connected` at the same time. That is a property of the local state machines, not of the link.

The relay flaps also intensified rather than eased: the same run logged two to eight `Lost connection to relay server: Ping timeout` events per process (home relay rotating `euc1-1`, `use1-1`, `aps1-1`), compared with seven in the 19:45 run. Direct-path formation needs roughly forty seconds in this environment (see the 19:45 pattern above), so runs shorter than that cannot distinguish "no direct path is possible" from "the traversal has not finished yet".

### Observed pattern: connected on both sides while nothing is delivered

In the same run both peers reported `Connected` on one relay connection for 34 seconds (20:32:53.7 – 20:33:27.7) and neither delivered anything: both `text_frame_written` events have no matching `inbound_stream_accepted` on the other side, and both messages were reported `failed` only when the process exited. `udp_tx_bytes` grew on both sides while `lost_packets` stayed `0` in the snapshots taken at `stream_opened` — a snapshot at that instant says nothing about the path afterwards, and the JSONL log does not sample path counters again while a delivery is in flight.

The receipt direction fails independently of the message direction. At 20:31:50.253 one peer sent a message that the other received at 20:32:00.809 (10.5 seconds) and answered with `receipt_write_finished`; the receipt never arrived, so the sender reported the message `failed` 26.6 seconds later although it had been received and displayed. Treat `failed` as "no confirmation", never as "the peer did not receive it", and always correlate both logs by `message_id` before concluding a message was lost.

## Correlating two clients

When reporting a problem, send both JSONL files unchanged. Records include:

- the local `local_peer_id`;
- per-run `instance_id`, `event_id`, and monotonic `seq`;
- wall-clock `ts_unix_ms` and `ts_utc`;
- local `monotonic_ms` for exact ordering within one process;
- the remote `peer_id` when known;
- shared `message_id` and, when relevant, local `connection_id` and `stream_id`;
- transport path metadata and counters when Iroh exposes them.

Use `ts_unix_ms` to align the two computers approximately. Use `seq` and `monotonic_ms` to establish exact order inside each client. A local `connection_id` can be reused after a connection closes. Restrict its use to one connection lifetime. Correlate clients by `message_id` and check `stream_id` within the corresponding connections.

Message bodies, private keys, and device secrets are not written to the diagnostic log. The logger records message sizes and protocol metadata rather than message content.

## Receipt events

`receipt_write_finished` means the local process finished writing its response to a stream. `receipt_received` means the sender's runtime read the remote response. A local stream `finish` is not proof that the remote runtime read the receipt. There is no third receipt acknowledgement in the current CBOR v1 protocol.

`Delivered` is therefore a transport/runtime acceptance state. It is not a read receipt and does not prove durable storage.

## Quick filters

Filter both files by a shared message ID:

```sh
jq 'select(.message_id == "<message-id>")' /tmp/rathole-client-a.jsonl
```

Focus on connection, receipt, and delivery events:

```sh
jq 'select(.event | test("connection|receipt|delivery|path_event|path_refreshed"))' /tmp/rathole-client-b.jsonl
```

Path-transition correlation uses `peer_connection_path_event` (individual Iroh path lifecycle notifications) and `peer_connection_path_refreshed` (selected-path snapshot after re-reading `Connection::paths`). Compare `path_event_kind`, `path_id`, and `path_kind` against `message_delivery_started`, `stream_opened`, `text_frame_written`, and remote `text_frame_received` timestamps. A local `text_frame_written` event is not proof of remote receipt.
