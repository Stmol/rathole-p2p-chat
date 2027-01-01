# Rathole Architecture

This document is a map of the current implementation. It explains which layer owns a responsibility and where a detailed contract lives. It is not a product roadmap and does not replace the engineering rules in [`AGENTS.md`](../AGENTS.md).

## Runtime shape

```mermaid
flowchart LR
    CLI["CLI parsing"] --> APP["Application bootstrap"]
    APP --> STORAGE["Identity and contacts storage"]
    APP --> DISCOVERY["Explicit Nostr discovery and NIP-05 verification"]
    APP --> SESSION["ChatSession"]
    APP --> TUI["Terminal UI"]
    SESSION --> NETWORK["Iroh chat transport"]
    NETWORK --> PROTOCOL["Versioned CBOR protocol"]
    TUI --> SESSION
```

The main boundaries are:

- `src/cli.rs` parses command-line arguments.
- `src/application.rs` bootstraps identity, storage, logging, the chat session, and the TUI.
- `src/domain/` contains product concepts that do not depend on Ratatui, Crossterm, filesystem access, or Iroh runtime objects.
- `src/storage/` owns credential storage, the public account pin, contacts and relay configuration.
- `src/network/` owns the Iroh identity boundary, online chat transport, Nostr relay exchanges and HTTPS name resolution.
- `src/protocol/` owns the standalone v1 CBOR document contract. See [`src/protocol/README.md`](../src/protocol/README.md).
- `src/tui/` owns Ratatui rendering, input mapping, local presentation state, and UI effects.

## Identity and contacts

The local Iroh `EndpointId` identifies the device. A separate Nostr `AccountId` identifies the account by its canonical NIP-19 npub. The normal profile stores two independent secrets in separate OS keychain entries. Development derives its account from its development device secret as described in [`development.md`](development.md).

Bootstrap and role changes take the profile lock before the identity lock. Account inspection can read a completed profile under the identity lock alone. If migration is required, inspection releases that lock before acquiring the profile lock and rechecking state. The TUI retains the profile lock through shutdown.

The migration coordinator verifies legacy documents against credentials, backs up public inputs and compares the reopened SQLite database with the validated source. The atomic switch of `account.npub` to a format marker makes `rathole.db` authoritative. The separate progress record allows restart during installation or cleanup and detects missing adopted state. See [profile migration and recovery](development.md#profile-migration-and-recovery).

The database binds the local peer ID and account pin to an owner, pending or linked role. A clean device commits an owner-specific request before releasing signed consent. Until linking, the device can repeat the request for this owner and cannot start chat, expose a local account or change permissions. Linking replaces the pending proof with the owner's verified signed roster. Bootstrap verifies membership of the actual local secondary on every launch without loading an account signer. Each role change preserves the local transport identity. A linked device cannot approve peers on behalf of the owner or issue invitations.

Contacts are local and one-way. Adding a contact validates and stores an `EndpointId`; it does not prove that the peer is online, reachable, or willing to communicate. The chat transport authorises incoming traffic by comparing the authenticated Iroh peer identity with this local contact allowlist.

The application accesses the Nostr signing key during owner bootstrap and local signing, including explicit publication. The TUI receives public identifiers. A private invitation contains a signed Nostr event and Iroh device consent. Inspection verifies the evidence offline. Acceptance also requires an independently confirmed account npub and an open seven-day import window. Both parties must approve each other for two-way chat.

The `discover` commands operate independently of Profile's publication schedule. The primary signs the same roster used for private invitations and stores it under the profile lock before sending. A relay acknowledgement cannot establish global propagation. NIP-05 additionally requires an exact HTTPS mapping and matching signed kind 0 metadata. CLI lookup needs no local identity and cannot grant permission. Adding fetches fresh evidence before acquiring the profile lock and uses the same approval path as an offline import, including a final expiry check and local revision history. Neither a domain nor a relay can bypass device consent or the independently confirmed account key.

SQLite v2 gives each independent device and each verified account a profile-local `ContactId`. An optional local alias carries no authority. Each active endpoint belongs to exactly one contact through a distinct `GrantId`. A continuous grant keeps its ID across roster renewals and restarts. Regranting the same endpoint to the same contact creates a fresh grant. The repository checks signed membership and revalidates the latest accepted event and device signatures even after the last grant disappears. Import expiry does not end an existing approval.

An application conversion requires separate confirmation of an exact verified roster matching one independent contact. It preserves the contact ID and alias and replaces the independent permission with fresh signed grants in one transaction. Neither CLI approval command authorises conversion.

Public name search holds the text, candidate keys and signed version identifiers in a single foreground request. It checks retained history without writing to it. Selecting a result starts a separate lookup by author. The selected key remains a filter through review and commit. A relay response cannot pin it.

Account lookup commits authenticated discovery history before offering a decision. Cancellation leaves that history intact. The session owns the one-use decision and its exact snapshot. A supplied trusted public identifier pins a key before dispatch. Both a new address and a selected name result require independent comparison of the full account key. The TUI receives the proposed action and permission differences, never a proof it can substitute at commit.

The same search reads a signed kind 0 profile alongside the device roster.
The metadata reader validates display labels independently of address
verification. An active friend's confirmed profile is committed with the
evidence even when a device update still needs approval. For any other
friend, approval or conversion stores the eligible profile together with
the grants. The session projects the public name from that cache and
preserves a current badge only while the signed evidence permits it.

Secret-bearing metadata cannot be saved as evidence. Safe competing
events remain in the database. The contact book keeps the rejected
event's timestamp in memory to block equal or older names and address
claims during this session. SQLite v5 requires complete signed events,
so this extra protection ends at restart. Address badges also expire
when the session ends.

Confirmation checks the current request, search policy, account, signed roster, import window, and the complete reviewed state including grant instances and evidence. A changed snapshot requires a new search. The locked writer saves any reviewed address proof in the same SQLite transaction as the grants. Reconciliation compares the whole snapshot including the binding before publishing permissions. A repeated active roster can gain a reviewed address without replacing any grant. An identical roster cannot restore a local removal.

Each active local contact has one sidebar row, draft, unread count and transcript keyed by ContactId. The application groups the verified active grants and their individual connection diagnostics under that identity. Equal labels do not merge contacts. Inspecting a device changes neither routing nor authority. A confirmed contact removal revokes every grant together, including reconnecting account devices. For an independent device the application rechecks the live connection state and refuses removal while connecting.

Contact notices and destructive confirmations identify their target by
`ContactId` or the exact grant. The TUI resolves the current display label
from the committed row independently of selection. A local alias takes
precedence over the signed name and current address. Compact labels can
include key suffixes to distinguish namesakes. The full npub remains
available in Friend details for independent comparison.

Removing an approved device disables just that endpoint, even during a connection attempt. The highest revision remains recorded. Replaying a removed revision fails. Explicit approval of a newer roster authorises all current devices, including previously removed ones. Signed withdrawals take effect only for the corresponding account on clients accepting the update.

The application can also remove all grants for one contact in a single decision. Transport admission waits while chat commits, reconciles and publishes the allowlist. After a write error chat reopens the store under the profile lock. If the old permissions remain, the edit fails. If the proposed permissions are present, chat applies them and reports the error. An unverifiable or unexpected result clears access and stops chat. Cleanup runs after publication. A cleanup error cannot reinstate a grant for a connected or reconnecting device.

Both profiles refuse to create a replacement device when a public account pin exists. Local account creation grants no contact permissions and makes no Nostr network requests. An npub cannot restore lost signing access. Deleting a marker or restoring an older profile can lose the device role and withdrawal history.

## Profile and publication

After adoption, SQLite upgrades run offline under both locks. The writer
rechecks the verified source in an immediate transaction, compares all
decisions and endpoint owners before commit, then reopens and compares
again. In v5, each publication kind has its own generation, exact approved
event and per-relay reservations. Only kind 32187 inherits old consent.
Retries use the approved bytes for each kind independently of later edits.

The signed profile cache is independent of discovery history, private
names, aliases and approved events. The repository permits a cache entry
for an established local account or an active verified friend. Removing
the final grant clears that friend's cache and refresh schedule atomically.

### Friend name checks

The chat session owns one cancellable profile-only request at a time.
One-time checks use the reviewed search list and pinned account. Daily
checks use a separate set of search destinations approved for this local
profile. Startup and live settings edits can only restrict that set.
An active grant is required even if signed history still exists.

The session wakes for due work independently of open panels. It reads
one account at a time with concurrent queries to the approved relays.
Manual operations and open approvals take priority. Cancellation drops
the socket group and invalidates its generation. On completion the
writer checks the pinned account, grant instances and current policy,
then merges authenticated evidence with all retained history for that
account. One SQLite edit saves that history, any confirmed profile and
the applicable schedule. No transaction spans a network wait.

The contact projection reuses the same label and address rules as a
combined search. It preserves current device routes without replacing
transport permissions. Only an explicit address recheck can restore a
lost badge. See [daily checks](development.md#friend-name-checks) for
disclosure, timing and recovery.

### Publication ownership

The session owns one locked `ContactBook`. It serializes name edits, roster issuance, approval, reservation, opt-out and receipt writes with contact edits. The verified local name belongs to this installation only. Startup drops the signing authority before starting chat. Primary operations reacquire credentials under the existing lock only for local checks and signing. Neither a pending review nor a socket retains a signer. A linked device can share the account and edit its name but has no owner controls.

The TUI receives a public snapshot. The application keeps one consumable Profile review, identified separately for sharing, publication and daily checks. Replacing or dismissing it drops pending checks. Only selected public hints undergo DNS checks for sharing. Confirmation must match the request, account and ordered selection. The session owns one lazy clipboard for all copies. A bare npub needs no network access.

The public draft starts from a safe local name when available. It remains in the overlay until the owner selects what to publish. Before a kind 0 read, the owner reviews the union of configured search relays and selected name recipients. The application checks their signed responses against retained evidence, cached self metadata and the approved event. A first profile requires complete empty results from at least two sources and no conflicting local history. A confirmed latest profile permits missing coverage elsewhere, disclosed during review. A missing handle takes the draft value. Existing handles, other metadata and event tags carry over. The CLI uses the specified relay and local history only.

One confirmation covers the reviewed name, device list or both. Preparation failure grants no new consent. The repository saves selected approvals together, while attempts, acknowledgements and cancellation remain scoped to the event kind and relay. Only the device list has an import window. A receipt records acceptance of that event at that relay and makes no claim about search indexes.

Preparing a renewal may commit a newer signed event and invalidate old retries even if the user dismisses review. Both preparation and approval check owner credentials on the blocking pool. Only public results return to the session. Dismissing a pending request drops its future, so a delayed result cannot commit a roster or consent. Before writing, the session rechecks the owner proof, settings, time and the selected scope. Closing Profile leaves approved work running. Stopping revokes consent and signals active submissions. Bytes already sent can remain with recipients.

Startup reconciles settings before binding. During chat the session wakes for due attempts, renewal and expiry, using the [persisted retry policy](development.md#publication-and-recovery). It reserves one bounded round before connecting. A reservation error pauses dispatch and new publication approvals until restart, even across settings edits and Profile refreshes. The owner can still stop publication or withdraw destinations. Detached submissions hold no mutable book or transaction across network waits. Each result returns separately to the session and must match its original reservation before affecting coverage. A failed exchange leaves chat running. An unverifiable write stops the session.

The blocking pool checks credentials before connecting and again before sending. A profile-local mutex serializes background SQLite reads with book writes and recovery because the rollback journal does not wait for readers at commit. Credential checks acquire the identity lock first and release database access before calling the keychain. They verify the same owner proof and pending reservation afterwards. The async sender checks cancellation and time again before using the result. Shutdown drops hint checks and aborts and joins submissions before closing the endpoint. The binary bounds the final wait for outstanding system DNS and keychain calls. A detached credential check cannot write or open a socket.

## Chat session flow

For a normal TUI launch:

1. The application takes the exclusive profile lock and resolves chat settings before opening credentials. Startup and read-only `rathole relays` both validate `config.toml`, using the legacy v2 relay list or shipped defaults only before adoption. Startup establishes the new document and marker under the lock. See [settings and recovery](development.md) for the file locations and recovery procedure.
2. The effective mode comes from `RATHOLE_IROH_PATH_MODE` when present, otherwise from the profile. Auto and relay-only require an enabled relay. Inspection can show an unusable policy without writing any files. Startup refuses it before binding.
3. The application loads or creates the local device and account identities, initialises logging, loads contacts and starts one `ChatSession` with the effective mode. The application and session retain the profile lock through terminal restoration and transport shutdown.
4. The transport creates one peer session per approved endpoint and reports `Connecting`, `Connected`, or `Not connected` as local connection state. These states are not presence claims.
5. Each message opens a bidirectional stream on its chosen device's primary connection. When opposite dials overlap, the higher endpoint ID keeps one standby until the peer settles the choice or the pair is replaced or retired. The lower ID controls release. It allows up to a minute for Auto NAT traversal or ten seconds of inbound grace in single-transport modes.
6. Iroh can apply one route to several connections. Path observations alone leave a selected primary in place. If only a retained candidate has a route, or the primary closes and a candidate is live, the session promotes that candidate.
7. Each actor owns one outbound attempt or retry timer and releases its dial permit on shutdown. An inbound success clears backoff. A simultaneous outbound handshake may still finish, but its failure cannot overwrite a working primary's state. Already admitted messages can wait for recovery within their original deadline. New submissions require `Connected`.
8. The session retries after more than fifteen seconds without a selected route or incoming QUIC frame progress on the primary. Keepalive traffic can sustain an idle session even while the route is unknown. During delivery the actor also retires a connection after ten seconds of outgoing traffic without received bytes on the same selected path, or on a transport error or timeout. Progress and path changes reset the sampled window. Home-relay transitions are logged separately.
9. Message bodies, delivery state, unread counts, drafts, connection state, and recovery diagnostics remain in memory. Restarting the application clears them.

Outbound admission waits for QUIC handshake confirmation within the dial budget. A new authenticated dial can supersede an apparently live connection to the same contact after a restart. The session distinguishes overlapping and late handshakes by local event order as described in the [transport contract](../src/network/chat/README.md#connections-and-streams). An active exchange stays on its original connection under the original deadline and stall check. Its failure cannot retire a different primary.

The running session owns one settings store for both networks. Each edit carries the revision of the reviewed snapshot. Row indices apply only within that revision, even if a removed row returns at the same index. The writer verifies the exact saved bytes before editing. A confirmed update replaces both sections and the active and saved mode together. External divergence blocks both editors, search, sharing and publication until recovery and restart.

Nostr edits use the same profile guard and leave the Iroh endpoint running. Changes to search destinations, public sharing hints or publication eligibility invalidate the corresponding checks and reviews before saving. Removing eligibility cancels submissions to affected operators. The session refreshes Profile and retry scheduling from verified decisions even if the file write fails after withdrawal. Restoring eligibility never restores consent. Unrelated approved targets keep their reservations.

A launch override keeps subsequent mode selections temporary. Relay changes persist even under an override. The session checks both saved and active modes before removing the last enabled relay. Saving direct-only enables local mDNS announcements on future launches without an override as described in the [transport contract](../src/network/chat/README.md).

Before binding a replacement, the session checks for external edits and saves any changed policy. A failed write before replacement leaves chat unchanged. A failed parent sync requires a matching visible document and successful retry. The session reports the retry or stops chat with a recovery error if durability remains uncertain. A crash between save and bind leaves the visible document as the next launch policy.

A failed bind keeps the previous endpoint. The session restores the exact prior bytes only if the saved candidate is still current. A failed restoration reports both failures. External changes or a failed restoration block settings edits until recovery and restart. Dismissing the warning leaves saved state unverified. Shutdown still returns the recovery error after closing the endpoint, even if the TUI exited during binding. Before restarting, verify the mode and relays while stopped. A direct-only mode left on disk can repeat LAN announcements.

A successful bind keeps the same device identity and contact grants. The session closes the old incoming queue to new admissions, publishes accepted messages still buffered there and retires the old endpoint. Cleanup errors appear alongside the applied policy without reverting it. Settings diagnostics record outcomes and mode without raw settings errors. Relay paths remain in configuration and transport. TUI rows and selected-path diagnostics expose only origins. Trace filtering covers nested spans as well as event fields.

An inbound handshake must retain the same authenticated peer and grant from start through attachment. Replacement retires the old session even when the endpoint is unchanged. The application forwards each admitted incoming text to its captured conversation, including after removal. A late outcome settles only its original outgoing message. Retired grants cannot change routing or diagnostics, even after reapproval. A transport replacement discards old status events and resets connection diagnostics while retaining routing evidence for continuous grants.

The current chat is online-only. It has no offline mailbox, durable message history, automatic re-delivery of messages with unknown outcomes, read receipt, presence exchange, multi-device synchronisation or file transfer. Connection recovery never re-sends a message whose outcome is unknown.

For each manual send, the session selects one connected, approved device. It first considers devices without an outstanding `UnknownContact`, preferring the last successful destination, then the signed primary, then the lowest canonical peer ID. When all connected devices have rejected the sender as unknown, the UI explains the approval requirement. A new manual send uses the oldest outstanding rejection among connected devices. A fresh rejection moves that grant to the back. A disconnect leaves its place intact.

The session processes completed exchanges in local completion order before publishing each outcome. Only a matching acceptance establishes the last successful destination, clears that grant's rejection and yields `Delivered`. Incoming text and other rejection codes provide no such evidence. `Unconfirmed` means the runtime could not establish the outcome, including a missing or invalid receipt. Neither rejection nor uncertainty triggers forwarding to a sibling.

Each contact has an editable draft and at most one pending or previously refused editor. Admission discards only the submitted editor. If no device is connected or the chosen grant refuses admission, the application makes no further attempt. Refusal restores the text or allows manual switching with Ctrl+R if the next draft already contains text.

The detailed transport boundary, stream lifecycle, limits, and deadlines are documented in [`src/network/chat/README.md`](../src/network/chat/README.md). The wire-level frames and encoding rules are documented in [`src/protocol/README.md`](../src/protocol/README.md).

## TUI boundary

The session keeps the mapping from a continuous grant to its Iroh endpoint. It projects account keys, local contact and grant numbers, and signed roles into the TUI. Independent contacts have no account or roster role. Conversion preserves the conversation's `ContactId`, retires the independent `GrantId` and creates fresh grants with roles from the signed roster. Reconnect and device removal carry the exact grant back to the session. A send carries only the contact number.

Interactive output omits endpoint identifiers and raw error chains, including at startup and after terminal restoration. The technical logs retain endpoint correlation. Clipboard requests resolve to the current account, a checked friend account or a confirmed Profile share. Message and alias text never serves as routing input.

`TuiApp` is the application-facing TUI orchestrator. It owns `TuiData`, global panel focus, the selected `UiConfig`, application status, and the application of `UiCommand` values. Components keep temporary presentation state such as selections, drafts, cursors, scroll positions, and modal choices locally.

Renderers receive typed props, component configuration, and theme data. They render without mutating application data; requested mutations are returned as UI commands and validated by `TuiApp`. The complete contributor-facing TUI rules are maintained in [`AGENTS.md`](../AGENTS.md#tui-component-architecture).

## Documentation map

- [`README.md`](../README.md) — product overview, current MVP, requirements, quick start, and basic controls.
- [`development.md`](development.md) — contributor setup, local development identity, validation, and OpenSpec workflow.
- [`diagnostics.md`](diagnostics.md) — collecting and correlating paired chat diagnostic logs.
- [`src/protocol/README.md`](../src/protocol/README.md) — strict v1 CBOR wire contract.
- [`src/network/chat/README.md`](../src/network/chat/README.md) — Iroh chat transport contract.
- [`AGENTS.md`](../AGENTS.md) — engineering, security, architecture, and TUI implementation rules.
- [`openspec/config.yaml`](../openspec/config.yaml) — concise context used when OpenSpec creates change artifacts.
