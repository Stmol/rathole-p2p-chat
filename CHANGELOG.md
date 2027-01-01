# Changelog

## [Unreleased]

### Added

- Search for a public name in **Add friend**. Choose who receives the text, distinguish matches by key suffix and review a separate lookup of the selected account's profile and devices. Compare the full Nostr ID with your friend before approving access.

- Check a friend's public name once from **Friend details** or approve daily checks on selected relays in **Profile**. Daily checks start off on each device. Review which operators will learn your friends' keys, see stale names and retry times, or stop checks without changing chat access.

- Friend search now looks up signed public names alongside devices. Private aliases take priority, matching names include key suffixes, and details show NIP-05 verification separately. Use **Refresh name and devices** to check an existing friend without changing access.

- In Profile, review a public name and a device list together or separately. Each has its own destinations, retry settings, results and stop action. Rathole checks for existing signed metadata before updating the display name. Local edits stay private.

- Open Relays with `2` and press `n` to manage Nostr search and publication preferences independently of Iroh chat. Review edits before saving. Removing a publication destination or turning off its eligibility withdraws consent for future submissions there.
- Relay entry hides typed and pasted URLs. The Iroh chat editor shows numbered origins so rows with different paths remain distinguishable without revealing the paths.

- Press `f` to find a friend by npub, nprofile or NIP-05 address. Review destinations and device permissions before adding a friend or linking an existing device-only conversation. Search can continue while you chat.
- Press `d` to edit a local alias, copy a friend's Nostr ID, refresh a name and devices or recheck an address. Review warns about restored permissions and address checks flag reassignment.

- Press `p` to edit a local display name, copy your Nostr ID or review optional public hints before sharing an `nprofile`. Skip setup with `Esc` to start chatting without publishing.
- Primary devices can review, publish, refresh and stop a signed device list in Profile. Check confirmations and renewal status per account, with results for each relay and optional retries across restarts. Stopping cannot erase remote copies.

- Opt into public discovery with `rathole discover publish` on a selected Nostr relay. Publication exposes active and withdrawn device IDs. Find friends by npub or a hosted NIP-05 name with `discover lookup`, then confirm their full npub with `discover add` to grant access.

- Link additional devices without sharing the owner's account key. Use `rathole devices` for offline requests, approval, linking, listing and withdrawal. Friends must accept the updated roster for a withdrawal to take effect.

- Exchange signed invitations privately with `rathole invite create`, `inspect` and `accept`. Confirm the account before granting chat access and check its device in contact details. Close the TUI before creating or accepting invitations.

- Each profile now has a persistent local Nostr account. Run `rathole account` to print its public `npub` offline, or press `p` to see it and your device role in **Profile**.

### Changed

- **Save privately** is the default at first launch. **Publish profile** now covers first publication, updates and renewal, with guidance on choosing separate recipients for names and devices.
- **Add friend** identifies the lookup method before sending and explains how to use a trusted ID or address when name search fails. A private alias is optional. Contact confirmations and name check notices use the same labels as chat.

- The TUI now uses public Nostr accounts for adding friends and sharing IDs. Device menus show roles and local numbers. Existing device-only contacts remain available, but manual peer ID entry and copying have been removed.

- **One-way upgrade to SQLite v5.** Clients limited to v4 or earlier cannot reopen the database. The offline upgrade preserves local display names, device list approvals, confirmations and remaining retries. It leaves public profile publication and background refresh off.

- **Profile compatibility.** Chat startup upgrades `config.toml` to v2 with [separate Nostr preferences](docs/development.md#nostr-preferences). SQLite retains discovery evidence and per-relay publication decisions. Earlier readers cannot open the upgraded files. Publication stays off until explicitly approved. CLI discovery still uses only the specified relay and never schedules retries.

- Each verified contact now has one conversation, draft and unread count across approved devices. Each manual send targets one connected device. A missing approval is shown separately from uncertain delivery. Use **Next device** to inspect, reconnect or remove one device, or **Remove contact** to revoke all its devices.

- Each friend keeps a stable local identity across device changes. Current permissions and removals carry over, and independent devices stay separate.

- **One-way profile upgrade.** The first operation that opens your identity verifies and moves public account data, signed device lists and local contact permissions into `rathole.db`. Original public files remain in `legacy-backup/`. Older clients cannot open the migrated account. See [profile recovery](docs/development.md#profile-migration-and-recovery) before upgrading.
- The Relays tab now saves transport mode and relay choices together in each profile's `config.toml`. Saving Direct only repeats LAN multicast announcements of your public peer ID, local addresses and UDP port on subsequent launches. With `RATHOLE_IROH_PATH_MODE` set, mode changes last only until exit. Relay edits still persist.
- Preview settings with `rathole relays`. The TUI imports existing `relays.toml` v2 choices once, including empty and disabled lists. Older clients may use stale settings. Enabled rows control this device's home relay choices. A disabled relay may still be contacted to reach a peer.

### Fixed

- Failed publication stops pause the affected item and warn when consent remains on disk. A clock behind the published device list no longer prevents chat startup.
- Unix settings reject foreign ownership and group or other write access. Interrupted profile imports can restart after a crash during SQLite construction. Startup reports recovery steps without exposing private paths.
- Publication rounds reserve all due destinations in one transaction, reducing repeated verification and preventing partial reservations.

- Chat cards now follow terminal word wrapping and keep the draft cursor visible around wide and combined characters. Context menus wrap without narrowing selection indices.
- Startup rejects non-Unicode `RATHOLE_TRACE_FILTER` values without displaying their contents.

- A lookup of your own account now updates **Profile** if a newer or unsafe signed profile withdraws your name publication. Disabling publication on every previously approved relay prevents replay from the local cache alone.
- Contact checks, reconnect requests and removal warnings identify the intended friend even after switching chats. Compact lists keep distinguishing labels readable alongside unread counts.

- Relays now shows `n Nostr` in both compact and full hints. The `f` and `d` shortcuts apply only in Contacts. Nostr discovery offers `r Remove` only for user relays.
- Applying a change returns to the updated Iroh or Nostr editor. The selected relay stays in focus if it still exists.
- Owner startup now rejects corrupt signed device lists and lists for another account or primary device. An expired invitation can still be renewed.
- Account, invitation and device commands report output errors without panicking. If a change was saved, the error identifies the completed operation.
- Nostr relay URLs accept `@` in paths and queries such as `wss://relay.example/@alice?name=a@b`. Embedded credentials remain forbidden.

## [0.1.0-alpha.2] - 2026-12-31

Rathole now reconnects automatically when a peer returns. You can also reconnect manually, switch transport modes and manage relays from the TUI.

### Before testing

- Extract the archive for your platform and run `rathole` in a terminal. The macOS build is universal and is not notarized.
- Chat remains online-only and in memory. An `Unconfirmed` message may have arrived. Check with the recipient before sending it again.
- Direct-only mode advertises your public peer ID, local addresses and UDP port on the local network. Use Auto for relay fallback.
- If you tested a development build with a version 1 `relays.toml`, move that file aside before starting. Rathole creates a new file with the default relays. Re-add custom relays in the Relays tab.

### Added

- Automatic connection recovery per contact. A failed dial or a lost connection now schedules a bounded, jittered retry instead of ending the session's attempts, so two clients reconnect after a network change, a sleep/wake cycle, or a late start without restarting either process.
- A bounded wait for relay readiness before a session's first dial. Iroh's `bind` returns before a relay has been selected, so the previous implementation dialed into a window where no relay path existed.
- Explicit `Reconnect` action in the contact context menu, which attempts immediately and clears the accumulated backoff.
- Recovery diagnostics in the contact details panel: attempt count, time to the next attempt, and the last dial error.
- The Relays tab lets you switch between `auto`, `relay-only` and `direct-only`. Changing the mode rebuilds the endpoint with the same peer ID and re-establishes contact sessions.
- Local relay configuration: the shipped relay set, per-relay enable flags, and user-added relays are stored in `relays.toml` and applied as the endpoint's relay map.
- `RATHOLE_IROH_PATH_MODE` accepts `direct-only` in addition to `auto` and `relay-only`. Existing values keep their meaning.
- `just run-direct` (alias `rd`) for a direct-only diagnostic run.
- `rathole relays` reports the stored relay configuration and the configured transport mode. It is read-only and never rewrites the configuration file.
- Every launch captures Iroh's internal tracing events — path lifecycle, NAT-traversal rounds, relay status, and relay throttling notices — into a trace file beside the application log (`<log>.trace.log`). Startup prints both paths.
- `RATHOLE_TRACE_FILTER` overrides the captured trace targets and levels using `target=level` syntax. The default captures `iroh::_events` at debug level and warnings from Iroh's relay and QUIC layers.
- `incoming_connection_failed` records the transport-level remote address of the rejected handshake, so an unauthenticated inbound connection can be attributed without an established peer identity.
- Auto can retain one additional connection for up to a minute to allow both clients to try a direct path. Only the primary opens new outbound message streams.
- Direct-only now announces the public peer ID, local addresses and port via mDNS to the multicast LAN. The menu discloses discovery before selection. Auto and relay-only do not enable these announcements.
- A session follows the transport's own selection. When Iroh moves the selected path to a retained candidate, that connection becomes the session's primary without a new handshake, without leaving `Connected`, and without resetting the session duration. Closing the primary promotes a live candidate instead of reporting a disconnection.
- Recovery starts if the session has neither a selected path nor incoming QUIC frame progress on the primary for more than fifteen seconds.
- Home-relay health is observed and logged. One task per transport folds Iroh's relay status into an app-owned value and records one `relay_health_changed` event per transition, so a relay flap no longer appears only in the trace file. A stalled-path record reports whether the relay was unhealthy during that connection.
- A delivery with outgoing traffic and no received bytes on one selected path for ten seconds triggers recovery. Received data and changes of path reset the observation window.
- A message that was admitted but has not started its exchange waits for the next connection while the session is reconnecting, instead of failing as soon as the primary is momentarily absent.

### Changed

- Relay configuration now rejects credentials, queries, fragments and unsupported schemes. Remove these from existing `relays.toml` entries before startup. Relay edit events omit the URL.
- On macOS, `just dev` and `just run-direct` now require a signing certificate and launch the same verified copy at `target/debug/signed/rathole`. Their storage profiles are unchanged. Direct-only failures in contact details include a reminder to check for a pending macOS incoming connection prompt.
- A missing or invalid receipt now displays as `Unconfirmed`. The recipient may have received the text. No automatic resend occurs.
- The dial budget now depends on the transport plan: thirty seconds for a plan that may use a relay, ten for one that cannot. Relay handshakes in the acceptance runs took six to ten seconds at 120–770 ms round-trip time, and the previous ten-second budget aborted handshakes that were completing; the peer observed a closed handshake, which left the two clients disagreeing about whether they were connected.
- A delivery whose outcome is unknown — `TimedOut`, `Transport(_)`, or `PathStalled` — retires the connection it used, so the next message is not written into a connection whose state is unknown. Deterministic failures, such as a protocol rejection or a validation error, never retire a connection.
- The relay details panel reports configuration and the active transport mode. It no longer shows an unverified per-relay connection status.
- Failing dials and lost connections are no longer terminal for a contact session.
- `relays.toml` uses document version 2 and requires every field. If the file is incompatible, startup reports its path and the reason.
- A relay change that would leave a relay-using mode with no enabled relay is refused, naming the mode, instead of silently substituting another relay set.
- The chat transport documentation no longer claims that a relay-backed connection is immediately usable for delivery. A relay path is ready for message admission, but a selected relay path is not evidence that the relay is currently forwarding data; an impaired relay path surfaces as a delivery timeout because a message with an unknown outcome is never re-sent.
- The direct-path candidate is retained for the full minute while the primary is not direct, and for a ten-second grace window while the primary reports a direct path, because such a snapshot may belong to a connection Iroh is abandoning. A candidate younger than the grace window is no longer released as redundant.
- Updated Iroh and noq to 1.7.0 and refreshed compatible dependencies. Rathole still uses the v1 chat protocol.

### Removed

- Best-effort fallbacks that hid configuration problems: an unreadable relay configuration no longer falls back to the shipped set, and an unusable relay URL is no longer skipped.

### Fixed

- The TUI now attempts to restore the screen, cursor, paste mode and raw mode even when startup fails or a panic unwinds. Cleanup errors no longer prevent later restoration steps.
- Two clients that both failed their single startup dial could remain permanently disconnected, because neither side ever dialed again and recovery depended entirely on the remote peer.
- Simultaneous dials no longer cause both clients to close each other's primary after ten seconds. One side waits for the other to select the surviving connection. A close during delivery preserves a live alternative for the next text. The interrupted text is never replayed.
- A restarted peer can replace a stale connection even while it still reports a route. Outbound dials wait for QUIC handshake confirmation within the existing time limit. A working connection can survive a temporary lack of route selection after the peer changes UDP ports.
- Reconnect also works with a live primary. A pending attempt is reused, and a late failure cannot overwrite a working inbound connection.
- A full application queue returns the unsent draft and allows manual retry. If a second draft exists, `Ctrl+R` in insert mode switches between them. The rejected text can no longer be sent as part of the next message.
- A pending relay menu closes when the relay list changes. Brief observed relay outages remain visible in stall diagnostics.
- Adding a contact no longer forces a reconnect when an inbound handshake wins the race. A known closed connection cannot take the next queued message or expire its own live replacement.
- Switching transports preserves accepted incoming messages. Shutdown reports worker failures and still closes the endpoint. Removing a contact keeps access revoked even if session cleanup fails.

## [0.1.0-alpha.1] - 2026-08-05

First public alpha release of Rathole.

### What this release provides

- Direct peer-to-peer connections when network conditions allow them.
- Relay connectivity when a direct path is unavailable.
- One-to-one text chat between two running clients.
- Local one-way contacts addressed by Iroh Peer ID.
- A terminal user interface with contact management, connection status, path diagnostics, and message delivery status.
- Automatic persistent device identity stored in the operating system Keychain.

### Why download it

This release is intended for real two-device testing. It does not require Rust,
Cargo, Just, development certificates, or a local build environment. Download
the archive for your platform, run the binary from a terminal, exchange Peer
IDs, and add each other as contacts.

### Known limitations

- Messages are online-only and kept in memory.
- There is no offline delivery, durable message history, account system, presence, multi-device sync, or file transfer.
- This is an alpha release and should not be treated as production software.

### macOS first launch

The macOS archive is not notarized. If Gatekeeper blocks the first launch, try
to run the binary once and allow it through System Settings → Privacy & Security
→ Open Anyway.

Do not share the device secret. Share only the public Peer ID.
