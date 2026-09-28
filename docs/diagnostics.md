# Chat Diagnostics

Use this runbook when investigating a live chat problem, especially when a message is visible on the remote client but the sender does not reach `Delivered`.

## Log files

Every launch creates a flushed JSONL diagnostic file and prints its exact path before entering the TUI. Without an override, the file is stored under the Rathole local data directory in `logs/`. The repository shortcuts put timestamped files next to the debug binary under `target/debug/rathole-logs/`.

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
- `direct-only` — relays are disabled, so a peer behind a restrictive NAT is unreachable.

Run both clients in the same mode unless the difference between modes is itself the subject of the investigation.

## Recovery events

Connection recovery is expected behaviour, not a failure, so a healthy run contains retry events:

- `connection_dial_started` / `connection_dial_finished` (`status = error`) — one attempt and its outcome;
- `connection_dial_timed_out` — the attempt exceeded the per-attempt budget;
- `dial_retry_scheduled` — the next attempt was scheduled, with `attempt` and `backoff_ms`;
- `transport_ready_wait_finished` — the bounded wait for relay readiness before a session's first attempt, with `status = ready` or `timeout`;
- `peer_connection_lost` — the working connection closed, which itself schedules a retry;
- `transport_rebuild_requested` / `transport_rebuild_completed` — the transport mode or relay set changed and the endpoint was rebuilt.

Direct-path candidates add their own pair:

- `peer_connection_standby` — a connection that lost the primary selection was retained as a candidate for Iroh's NAT-traversal attempt, with `hold_ms`;
- `peer_connection_standby_released` — the candidate left the standby set, with `reason` = `direct_path_selected`, `hold_expired`, `displaced`, or (through `peer_connection_lost`) the connection itself.

A candidate is only retained in a mode that configures both relays and direct IP, and only while the preferred connection is not already direct. Its presence in the log is therefore evidence that at most one peer had a working direct path at that moment: if the two peers disagree about who is on a relay, the side that lost the connection race is the one that would have been unable to punch without it.

A run in which `dial_retry_scheduled` repeats indefinitely with a growing `backoff_ms` means the peer was never reachable, not that recovery failed. Check whether the two clients share a transport mode that can reach each other at all.

## Iroh trace file

The application JSONL log records Rathole's own events. Iroh's internal `tracing` events — path lifecycle, NAT-traversal rounds, connection setup, relay status, and relay throttling notices — are written to a second file, created at the same time:

```text
<application log>.trace.log
```

With `RATHOLE_LOG_FILE=/tmp/rathole-client-a.jsonl` the trace is `/tmp/rathole-client-a.trace.log`. Startup prints both paths. The trace is one JSON object per line, so the same `jq` recipes work on it.

The captured targets and levels default to:

```text
iroh::_events=debug,iroh=info,iroh_relay=warn,noq=warn
```

`RATHOLE_TRACE_FILTER` replaces that value using the same `target=level` syntax, for example `RATHOLE_TRACE_FILTER=iroh=debug,noq=debug`. An unparsable value stops startup with an error naming it; it is never silently replaced by the default.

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

## Correlating two clients

When reporting a problem, send both JSONL files unchanged. Records include:

- the local `local_peer_id`;
- per-run `instance_id`, `event_id`, and monotonic `seq`;
- wall-clock `ts_unix_ms` and `ts_utc`;
- local `monotonic_ms` for exact ordering within one process;
- the remote `peer_id` when known;
- shared `message_id` and, when relevant, local `connection_id` and `stream_id`;
- transport path metadata and counters when Iroh exposes them.

Use `ts_unix_ms` to align the two computers approximately. Use `seq` and `monotonic_ms` to establish exact order inside each client. `connection_id` is local to one process; correlate the two machines with `message_id` and `stream_id` instead.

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
