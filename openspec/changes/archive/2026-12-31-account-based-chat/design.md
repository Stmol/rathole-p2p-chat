# Design

## Context

See [proposal](proposal.md). Change 04 supplies ContactBook, verified SQLite v2 Snapshot, LocalContact, ContactId and Grant { contact, id }. Its chat projection still uses Vec<Contact>, an endpoint allowlist, TUI ContactId = PeerId and a detached receipt waiter that emits directly to the UI. Grouping labels alone would keep all four sources of stale attribution.

## Goals / Non-Goals

Separate conversation lifetime from grant and live transport lifetime. Keep one bounded online exchange per manual submission and explicit one-way permissions. No protocol fields, dependency changes, persisted history, cross-device delivery or discovery. Test a changed committed projection through the bridge in 05. Interactive review, cancellation and live upgrade workflows remain in 08. Keep existing technical identification until 10.

## Decisions

### Network ownership — src/network/chat

Use (PeerId, Grant) from the application's verified snapshot for ChatTransport start, configuration, replacement and edit inputs. ChatClient send_text requires the selected peer, expected grant and text. State queries and manual dial require the same pair. Carry peer and grant in IncomingText, PeerConnectionEvent and DeliveryHandle alongside existing metadata. Keep wait() and wire receipts unchanged. ContactId and peer together cannot identify A's second grant.

Replace endpoint membership with exact grant equality. Capture the permission snapshot before asynchronous inbound handshake, identify the authenticated remote via Iroh and compare its captured and current grants before attachment. Fail closed on change. Bind each session, dial, queue entry and stream task immutably to its grant. Under a consistent sessions then allowlist lock order publish the new committed map and detach replaced actors, including a changed grant for an unchanged peer. Shut down outside locks. No promotion or reconnect can transfer an old connection. Preserve 04's synchronous edit gate, verified rollback, stop on unresolved permissions and visible cleanup errors.

Check the expected grant at enqueue and before dispatch. For inbound publication, reserve bounded capacity without holding the edit gate, then check session grant and publish under the same gate before Accepted. Preserve prompt UnknownContact for unauthorised traffic and bounded cancellation on saturation. Never await network I/O under the gate. An unstarted queued message may wait for recovery only within its original grant and deadline, as required by nonblocking-direct-path-upgrade. Once an exchange starts, never open another stream for it.

### Application ownership — src/application.rs and src/application/

Project ContactBook's verified decisions once per startup and committed edit. Use LocalContact for identity and label, Snapshot ownership for active grants and the verified roster's actual primary even when that primary is locally removed. Neither flattened endpoint order nor display order proves role. Retain the same projection through transport rebuild. Keep routing and endpoint lists in SessionRuntime. Pass public display data to the TUI only.

A SendText effect expresses contact and text. At handling, resolve its single destination against current connected, approved grants using [Per-device chat delivery](specs/verified-invitations/spec.md). Use the most recent matching Accepted receipt for a current grant as the contact's preferred destination. Skip it if disconnected or rejected. Use canonical peer order for secondary ties. Keep a per-contact ordered list of outstanding UnknownContact grant IDs. Remove and append on fresh matching rejection, delete on matching success, prune retired grants. Skip disconnected entries without moving them. Use local completion order, never remote timestamps. Inbound text cannot prove reciprocal approval. Keep evidence across rebind for continuous grants, clear it on process restart.

Pass exactly one chosen pair to the transport. If refused, return the existing draft refusal immediately. Never enumerate alternatives after selecting. At admission retain the handle's peer, grant and message ID as a single submission record. Emit queued before settlement. Return typed completions to the runtime event loop instead of letting detached tasks update the UI independently. Update routing before publishing an outcome. Match only the original local submission, including direction and message ID. Preserve explicit UnknownContact separately from other rejections and uncertain outcomes. Never log text or secrets.

A retired grant's valid receipt still settles its own submission without changing fresh routing. Deliver accepted inbound records by captured contact even after the last device disappears. Keep original in-memory conversation state separate from active rows until pending work settles, without restoring access or creating a row for a removed grant. Drain accepted records once during rebuild, including outstanding sends into the old receiver. Discard old status receivers and filter live status by exact current grant and session source. Preserve existing failed-bind rollback and cleanup reporting.

### TUI ownership — src/tui/

Replace the endpoint alias with domain ContactId in conversation actions, commands, selection, transcripts and component state. Send by contact only. Use one pending submission per contact, with an explicit request identity if needed to distinguish delayed responses. Preserve Ctrl+R retry and new edits independently. Apply commands through TuiApp, including reconciliation by stable ID when reordered. Keep accepted text and outgoing settlement independent of current sidebar membership. Never match incoming remote IDs against outgoing rows.

Construct ContactView from LocalContact, Vec<DeviceView> and an approval-required flag. Publish ContactsReplaced(Vec<ContactView>) on membership or connection changes. Derive label, account, approved device count and aggregate state from that projection while preserving local unread state. Use RemoveDevice(Grant) and RetryContact(Grant) for exact displayed grants and refuse stale targets. Provide a separate confirmed RemoveContact(ContactId) for all grants, including reconnecting devices. Keep selection for inspection separate from routing. Preserve typed props, terminal-safe text, narrow layout, component config and side-effect-free renderers. Migrate demo, preview and scenario tests together with callers.

## Risks / Trade-offs

- A revoked grant can still have an accepted message in transit → distinguish admission checks from delivery of already accepted records. Exactly once here covers local forwarding, with no v1 receiver deduplication guarantee.
- The unknown-contact handler closes after its reply → wait for observed reconnects before comparing priorities across manual attempts. Use deterministic barriers instead of sleeps.
- A lost receipt leaves remote acceptance unknowable → show Unconfirmed. Never infer delivery from connection state or another device.

## Migration Plan

Integrate the three boundaries together after 04. Remove obsolete endpoint-only chat entry points and migrate all callers and fixtures. Retain the v1 adapter where required by existing storage compatibility. Rollback uses an 04-compatible build against the same v2 store after shutdown. Session history is temporary.
