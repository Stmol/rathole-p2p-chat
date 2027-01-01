# Rathole

Rathole is a decentralised communication foundation for exchanging useful payloads such as messages and files. It is intentionally not a replacement for a feature-complete consumer messenger: its priorities are independent operation, extensibility, and compatibility with multiple clients.

The first client is a Rust terminal application. Future compatible clients may be TUI, web, native desktop, and mobile applications.

## Current MVP

- Each profile has a local Nostr account. Press `p` to see your public ID and device role. In Contacts, press `f` to find a friend by Nostr ID, address or public name.
- Contacts are local and one-way. Adding a contact stores an ID locally; it does not prove that the peer is online or reachable.
- All approved devices of a verified contact share one conversation, draft and unread count on this installation. A connected marker means at least one device completed a local handshake. It does not imply reciprocal approval.
- Each contact session reconnects on its own. A failed connection attempt or a lost connection schedules a bounded, jittered retry, and the session recovers without a restart once the peer becomes reachable again.
- The Relays tab separates Iroh chat transport from Nostr discovery preferences. Changing chat transport rebuilds the endpoint with the same peer ID and re-establishes contact sessions. A [launch override](#transport-modes) keeps mode changes temporary. Discovery edits leave chat running.
- `Delivered` means the remote Rathole runtime accepted the message. It is not a read receipt and does not make the message durable.
- `Unconfirmed` means no valid receipt arrived. The other person may still see the text. Rathole never resends it automatically.
- Messages, drafts, delivery states, unread counts, and connection state are in memory and disappear on restart. There is no offline delivery, re-delivery of messages with unknown outcomes, durable history, presence, multi-device sync, or file transfer yet.
- The normal profile stores separate account and device secrets in the operating-system keychain. Never copy or share either secret. Use `just dev` for local testing.

### Local account

**Upgrading is one-way.** Close older clients first. The first operation
that opens your identity moves public account data and contacts into
`rathole.db`. Rathole verifies existing permissions and saves the original
public files in `legacy-backup/`. Older clients cannot open the migrated
account. Existing SQLite profiles upgrade offline to schema v5. Chat startup
also upgrades `config.toml` to version 2. Clients limited to SQLite
schema v4 or earlier, or TOML v1, cannot read the corresponding upgraded file.
Keep using the current client and see
[profile migration and recovery](docs/development.md#profile-migration-and-recovery)
if startup fails.

The first launch of the TUI, `rathole account`, `invite create` or a valid
`invite accept` initialises a local Nostr account.
Run `rathole account` to print its full public identifier (`npub`) offline.
For the same profile as `just dev`, use `RATHOLE_STORAGE_PROFILE=dev cargo run -- account`.
The development account depends on the development device key. The public
identifier alone cannot restore a lost account.

Creating an account does not publish it to Nostr or change existing contacts.
The TUI no longer accepts or copies Iroh peer IDs. Existing device-only contacts
keep their permissions. You can rename, reconnect or remove
them, or link them to an account after reviewing a signed device list.

### Profile and sharing

An unnamed profile opens **Welcome to Rathole**. Enter a display name and
press `Enter` for **Save privately**, or `Esc` to skip this session. Your
name stays on this device. It never enters chat messages or invitations
and does not create a verified address. Public sharing starts off.
On a primary device with an eligible relay, `Tab` then `Enter` on
**Publish profile** saves the local name first and opens a separate
public draft. Nothing is selected or sent until you choose and approve it.

Press `p` in normal mode or choose **Profile** from the Contacts menu.
Check your full Nostr ID and device role here. A linked device can
inspect and share the account ID and edit its own local name. Only
the primary can inspect its publication results or approve a send.
Use `Tab` and `Shift+Tab` or the up and down arrows to select controls,
`Enter` to activate them and `PgUp` and `PgDn` to read long text.
`Esc` closes Profile and discards unconfirmed changes. Your chat draft stays intact.

**Copy Nostr ID** and the default **Share profile** action copy only
the bare `npub` offline. To include public relay hints, select each URL
and choose **Review sharing**. This checks DNS for the selected names.
Read the full account key and ordered URLs, then press `y` to copy
the `nprofile` once. The next share starts with no hints selected.
Sharing never publishes a device list.

### Find and approve a friend

In normal mode, press `1` for Contacts, then `f`. Type or paste a public
identifier or name. Input stays hidden until you press `Enter` for an
offline preview of the detected method and recipients. Never enter
private keys. Use `PgUp` and `PgDn` to read
each preview to the end. Press `Esc` to cancel.

**If you know the ID or address**, enter a trusted `npub`, `nprofile`
or NIP-05 address such as `amy@example.org`. This works independently
of name indexes. An address lookup sends the local name to the address
domain. Press a profile hint's number to allow that extra relay,
including DNS, for this request only. Continue to the key lookup below.

**If you only know a public name**, enter it in the same field.

1. Check the search text. Press each relay's number to select up to
   eight destinations, then `Enter` to search. Your configured search
   relays and the optional Ditto index (`wss://relay.ditto.pub/`) start
   unchecked every time. Disabling **Search** on a saved Ditto row
   removes the one-time option too. With no search rows enabled, you
   can still browse if the one-time index is available.
   Selected operators see your IP and search text.
   This step requests only public profiles. Rathole keeps the text and
   candidate list in memory and sends no contact list.
2. Read the source results below the matches. Some relays lack text
   search or return incomplete results. Up to 20 accounts can match
   a display name or handle. Different accounts can use the same name.
   Use the key suffixes to distinguish them, move with `Tab` or the
   arrow keys and press `Enter` to preview a separate key lookup.
3. Review the full `npub`. At least one configured search relay must
   be enabled for the device check. If an extra index appears, press its
   number only if you also want it to receive the key for a profile
   check. This separate choice starts unchecked and excludes devices.

Public searches on Ditto found existing Latin and Cyrillic names.
In a local two-relay test, the second relay found new names after
the owner published the profiles there. A receipt elsewhere cannot
guarantee indexing, replication or visibility on Ditto.
If search is unavailable or your friend is missing from those results,
ask them for their Nostr ID or address. Press `Esc`, then `f` to look it
up directly. Rathole never resends your query to a different index on its own.

**Look up the key and review access**

1. Check the destinations. Relay operators see your IP and the public
   key you search for. Press `Enter` to look up devices and the signed
   public name. Search grants no access and never publishes.
   A missing profile still allows lookup by key. An address requires
   a matching signed profile.
   A name may have changed since indexing or remain unconfirmed.
   Without a usable signed Rathole device list you cannot approve access.
   Ask the primary device owner to publish or renew **Device list** on
   a relay where you have enabled **Search**.
   Press `f` to chat while waiting. In Contacts, press `f` again to see the result.
   Press `Esc` in the search or review screen to cancel. Check each
   source's result. Even a successful relay can omit a newer record.
2. Anyone can choose a public name, including one that looks like an
   address. Compare the full `npub` with your friend through an independent
   channel, for example in person. For a name result or a new address,
   press `v` only if it matches. Check the revision, expiry and every device.
   **A newer roster can restore access you removed locally.** After
   reading the whole review, press `y` for the displayed action.
   **Add friend** grants access locally. **Link contact** replaces the
   indicated device-only permission with the reviewed roster and keeps
   the conversation. **Update devices** applies the changes shown.
   **Restore contact** grants local access again after removal and
   requires a newer signed roster.
   For two-way chat, your friend must also approve you.

You can add a friend without an alias. Adding another friend keeps
your previous selection. To set a private label, close the result with
`Esc`, select the new friend in Contacts and press `d` for **Friend details**.
Choose **Edit alias** with `Enter`. Save an empty value to clear it.
Without an alias, Rathole shows the public
`display_name`, then `name`, then a currently verified address, then
the shortened `npub`. The same label appears in the list, chat, details,
name check notices and contact confirmations. Matching friend names
include a distinguishing key suffix.
Device-only contacts without aliases keep their local contact numbers.
Use `PgUp` and `PgDn` in **Friend details** to inspect the full `npub`
on a narrow screen. `Tab` then `Enter` on **Copy Nostr ID** copies it.

**Refresh name and devices** searches by the pinned key after you review
the destinations. Existing friends' names can change as soon as a search
completes, even if you decline device changes. Your alias, conversation
and permissions stay intact. Startup uses saved names. Automatic name
checks require separate permission on this device.

**Recheck address** verifies the binding separately. Verification is
unavailable after restart, an unsuccessful check or a signed update that
drops the address. Reassignment removes the binding and keeps the
original account and permissions. To revoke all access, press `Esc`,
open the Contacts menu with `x` and confirm **Remove contact**.

### Check friends' names

For one friend, press `d` and select **Check name once**. Review the
pinned `npub` and all enabled search relays, then press `Enter` to check
or `Esc` to cancel. Each operator sees your IP and that friend's public
key. The check requests only the signed profile. It skips device lists,
address domains and relay hints and leaves daily permission unchanged.
Device-only contacts have no public profile to check.

**Daily checks start off.** On either a primary or linked device,
open **Profile** with `p` and select **Choose daily name checks**.
Toggle relays with `Enter` and choose **Review daily checks**. Each
selected operator can learn your IP and the public keys of **all current
and future active account friends**. Read the full list and schedule
with `PgDn`. Press `y` to approve this selection or `Esc` to cancel.

The first check is due immediately. Rathole checks one friend at a time
while running and resumes due checks after restart. A confirmed profile
or an empty response from every relay schedules the next check in 24
hours. A first failure schedules a retry in one hour, then further
failures defer checks by 24 hours each. A successful one-time check
can also satisfy the daily check.

**Friend details** shows the result and, when scheduled, the next
eligible time in UTC. Empty and failed checks leave a cached name marked
stale. A confirmed profile without a name clears the saved public name.
Checks preserve your private aliases and permissions.

In **Profile**, choose **Stop daily name checks** and confirm with `y`
to clear automatic checks and schedules on this device. Operators may
retain earlier queries. Saved names and publication approvals stay intact.

### Private invitations

Close the TUI before creating or accepting invitations. On the sending
device run `rathole invite create > invitation.json` and share the file
privately. Anyone who receives it can see and forward the association
between your public account and its current and withdrawn devices. Nothing is published automatically.

On the receiving device run `rathole invite inspect < invitation.json`.
Confirm the **full npub** independently with the sender, for example by
comparing it in person with their `rathole account` output. Then run
`rathole invite accept <expected-npub> < invitation.json`, replacing
`<expected-npub>` with that confirmed value. Inspection alone grants no
access. Repeat in the other direction for two-way chat.

Invitations accept one compact JSON event up to 16 KiB plus an optional
final newline. Import within seven days. Approved contacts stay authorised
after the import window closes. View the verified npub in contact details.
Remove the contact to withdraw access locally. Re-approval requires a newer
invitation. CLI import cannot convert a device-only contact. Use **Link
contact** during interactive discovery to approve a published roster
without losing the existing conversation.

**Check the whole list before accepting.** Acceptance approves every active
device. A newer roster restores even locally removed devices that the owner
still lists as active. The command prints active and withdrawn IDs to stderr
and identifies grants it will restore. Replaying the same invitation cannot
undo a local removal.

### Link another device

Close the TUI and use a clean secondary installation with no contacts,
signed contact history or issued invitations. Keep exchange files outside
the profile directory. Never send keys or copy profile directories.

1. On the primary, run `rathole account`. Check the full npub independently
   and set `owner_npub` to that value on the secondary.
2. On the secondary, run `rathole devices request "$owner_npub" > request.json`.
   This reserves the device for that owner and blocks normal startup until
   linked. You can repeat the request for the same owner. If refused, use
   a new installation with a fresh device identity. Never reset the profile
   to reuse this peer, since someone may already have approved the request.
3. Give the primary the request privately. Independently compare the full
   device ID printed on stderr. Set `expected_peer` to that ID and run
   `rathole devices approve "$expected_peer" < request.json > approved.json`
   on the primary.
4. Return the signed file and run
   `rathole devices link "$owner_npub" < approved.json` on the secondary.
   Run `rathole devices list` on either device to see its local snapshot.
   Only the primary can sign invitations, approve or revoke devices.
5. Send the signed file privately to each friend for inspection and
   acceptance as above. Each installation approves reciprocal invitations
   separately. Select the contact to chat. Each send goes to exactly one
   connected device. Contacts, drafts and chat history stay local.

Among connected devices without an outstanding approval rejection,
Rathole prefers the last device that accepted a message, then the primary,
then the lowest peer ID. **This device has not approved you** means the
selected device explicitly refused the message. Rathole never forwards
it. If all connected devices refused, **Approval needed** appears and
your next manual send tries the earliest rejection among them. Reconnect
alone does not clear a rejection. A successful receipt does.

To withdraw that device, run
`rathole devices revoke "$expected_peer" > updated.json` on the primary.
Send the update to each friend. **Withdrawal takes effect on each friend's
installation only when they accept the newer roster.** It cannot remotely
log out the device. Use `rathole invite create` on the primary to renew an
expired invitation. Restoring an older database can erase withdrawal
history and allow approval of an old request again.

If an account, invitation or device command reports an output error,
discard any partial output. A saved change remains in effect. Check
`rathole devices list` after linking, approving or revoking a device.
To share the current roster, run `rathole invite create` on the primary
instead of repeating an approval or withdrawal. For a pending request,
repeat `rathole devices request "$owner_npub"` with the same owner.

### Public discovery

Use private invitations unless you want anyone to find your device list.
**Publishing publicly links your npub to all current and withdrawn device
IDs.** Recipients can copy that information indefinitely. An expired
invitation can still reveal those links. Publication starts off.

Set `relay` to a trusted Nostr relay's `wss://` URL. Each CLI command
uses only the Nostr relay you specify. Publishing from the CLI is a
one-time request with no scheduled retries.
Close the TUI before using the CLI to publish or add a friend.
Only the primary can publish.

The [multi-relay discovery service](docs/development.md#profile-backed-discovery)
can compare signed responses and track publication per relay. Its
[Nostr preferences](docs/development.md#nostr-preferences) apply only
to that service. Selecting a relay grants no permission to publish
or share its URL.

In the Relays tab (`2`), press `n` for **Nostr discovery**. Select a row
with `Tab` or the arrow keys. Press `a` to add a root `wss://` URL
(`ws://` is allowed for a loopback IP). Both flags start off. Up to eight
rows are allowed, including disabled rows. Only user rows offer `r` to remove them.
The editor hides typed and pasted URLs. Press `Enter` to review an addition.
Read each change with `PgUp` and `PgDn`, then press `y` to confirm or
`Esc` to discard. After a successful save, the list shows the updated
preferences and keeps the selected relay. If you remove it, selection
moves to the next row or the previous one at the end of the list.

- `s` toggles **Search**. Search operators can see your IP and the public
  key you look up. Sending a text query requires a separate selection.
  If no rows are enabled for search, add or enable one before a device
  check. For direct `nprofile` lookup you can approve a one-time hint.
  Adding a search relay never includes it in daily checks. Disabling
  Search or removing a relay withdraws its daily permission before the
  settings file changes. Even if saving then fails, restoring that
  permission requires fresh approval in Profile.
- `p` toggles **Publish** eligibility. The primary device must approve
  publication separately. Removing a destination or disabling publication
  withdraws consent there and stops retries before the preferences file
  changes. Check warnings if saving fails. Withdrawn consent requires
  fresh approval even after re-enabling a relay. Remote copies can remain.

Saving Nostr preferences performs no lookup, reachability check or
publication. Sharing a URL as a hint requires a separate choice in Profile.

In **Profile**, choose **Publish profile** to start, update or renew.

1. Use `Enter` to select **Public name**, **Device list** or both.
   Both start unchecked. Edit the public draft independently of your
   local name. Choose destinations and retries separately for each item.
   To try name search, choose a relay that accepts and indexes profiles
   for **Public name**. For **Device list**, choose a relay your friend
   can query by key. These can be different operators. Add any missing
   destination under **Relays → Nostr** and enable **Publish** before
   returning to this review. A one-time index choice in **Add friend**
   grants no publication permission.
2. For a public name, choose **Review lookup destinations**. The search
   relays and selected name recipients will learn your IP and public key.
   Press `y` to check the latest signed profile. Creating a first profile
   requires at least two sources and complete empty results from all of
   them. A device-only review skips this lookup.
3. Check the full account key, proposed fields, destinations and retries.
   A public name replaces the whole profile. Rathole sets `display_name`,
   keeps an existing `name` handle and fills a missing one from the draft.
   Other fields and tags carry over. Check any gaps in relay coverage.
   For devices, review the active and withdrawn counts, expiry and revision.
   Preparing a newer list cancels retries for the previous list even if
   you leave review.
4. Read to the end with `PgDn`, then press `y` to approve the selected
   items together. If preparation fails, make a fresh selection to publish
   just one item. Each relay gets one attempt per approved event. Optional
   transient retries follow after 5 and 30 seconds, including across restart.

Closing Profile leaves approved work running. Each item has its own relay
results and **Stop publication** action. **Complete** means all selected
relays confirmed, **Partial** means some did and **Unconfirmed** means
none did. A receipt does not establish search visibility. Only the device
list has a seven-day import window. Renewal is due in the final 24 hours.
Expiry leaves existing chat permissions intact. Confirm a stop with `y`
to cancel pending work for that item. Remote copies and independent search
permissions can remain.

If Profile reports **Stop not saved**, the affected sends are paused for
this session. Retry Stop before restarting. The previous approval can
still resume on restart. If the device list is ahead of the system clock,
chat and Stop remain available. Correct the clock before publishing again.

```sh
rathole discover publish --relay "$relay"
```

Give your friend the chosen relay and confirm the full account npub through
an independent channel. For example, compare `rathole account` in person.
The friend sets `expected_npub` to that value and runs

```sh
rathole discover lookup "$expected_npub" --relay "$relay"
```

Lookup only displays verified information. Review all device IDs before
granting access with

```sh
rathole discover add "$expected_npub" "$expected_npub" --relay "$relay"
```

The first argument identifies who to find. The second pins the confirmed
account. A mismatch stops the add command before it contacts the relay.
Adding fetches the latest available list again and approves all
active devices, including previously removed devices on newer revisions.
Repeat in the other direction for two-way chat. Queries reveal the requested
key to the relay and a name lookup also reveals the name to its domain.

A positive acknowledgement covers only the selected relay. Relays can
omit newer events. Publish again after changing devices or to renew the
seven-day import window. Each friend must add again to apply a withdrawal.
Existing chat permissions do not expire automatically.

#### Host a NIP-05 name

Run `rathole devices list` and take the 64 lowercase hexadecimal characters
from **Public key (hex)**. For `amy@example.org`, configure your own domain
to serve the following JSON directly with HTTP 200 and a valid certificate
at `https://example.org/.well-known/nostr.json?name=amy`. Replace the
placeholder with that public key. Use a public DNS address and no redirects.

```json
{"names":{"amy":"<public-key-hex>"}}
```

On the primary, opt into name publication with
`rathole discover publish --nip05 amy@example.org --relay "$relay"`.
Rathole checks the domain mapping and the latest signed profile on that
relay and checks the signed history known locally. An existing profile
must already contain the matching `nip05` field. **If neither the relay
nor Rathole knows of a profile, a new minimal name profile may replace
metadata stored elsewhere.** Choose a relay that knows your
current profile. The profile and roster are independent writes. If only
the name was acknowledged, check the relay and retry publication.

Friends can now run `rathole discover lookup amy@example.org --relay "$relay"`
and, after confirming the npub independently,
`rathole discover add amy@example.org "$expected_npub" --relay "$relay"`.
The domain mapping and the latest signed profile must agree.

### Transport modes

Run `rathole relays` to preview the mode and relay list without opening credentials, writing files or starting the network. The output shows configuration only. To change it, focus the sidebar, press `2` for Relays and `x` for **Iroh chat**. Use `j`/`k` to select an action and `Enter` to open it. For a new relay, enter the URL and press `Enter`. The TUI shows the origin and uses row numbers to distinguish different paths on the same host. Review the change with `PgDn`, then press `y` to apply it or `Esc` to cancel.

After a successful change, the **Iroh chat** menu reopens with the updated settings. You can review another change straight away. Removing a relay selects the next row or the previous one if you removed the last row. Both editors still offer **Add** when the list is empty.

The TUI and `rathole relays` use the same order of precedence. Neither command has a mode or chat relay flag.

1. `RATHOLE_IROH_PATH_MODE` overrides the mode for this launch. Mode changes made during that session are temporary, even if the override matches the saved mode. Relay edits still persist. Invalid overrides stop startup and inspection.
2. Without an override, the profile's `config.toml` supplies the mode. Successful mode edits become the new default.
3. Before first use, the mode defaults to `auto`. The first TUI launch adopts the profile's existing `relays.toml` v2 list, including disabled entries and empty lists, or seeds the built-in set if no list exists. The old file stays untouched.

An override never bypasses validation of the saved settings. Edit the settings file only while the client is stopped. Saving in the TUI rewrites the document and drops comments. See [settings and recovery](docs/development.md#chat-settings-and-recovery).

Enabled rows are candidates for **this device's home relay**. Disabling a relay does not block it. Rathole may still contact it to reach a peer who uses it as their home relay.

The built-in relay set is bootstrap configuration, not an authority. The public relays operated by n0 are intended for development and testing; a production deployment should configure its own relays from the Relays tab.

Relay configuration is public. Use an HTTP(S) or WebSocket URL with a host and an optional public path. Credentials, queries and fragments are rejected, including in stored entries. Remove those components from existing relay settings before starting the new client.

- `auto` — relays plus direct peer-to-peer paths. Iroh picks the best usable path and falls back to a relay. This is the default.
- `relay-only` — direct IP transports are removed, so all traffic goes through a relay and hole punching is disabled.
- `direct-only` disables chat relays. Traffic can still go beyond the LAN. Local mDNS discovery advertises your public peer ID, local addresses and UDP port to devices on the multicast network, including devices outside your contacts. **Saving this mode repeats the announcement on each launch without an override.** Discovery does not grant chat access. A firewall, network filter or multicast isolation can prevent a direct connection. For relay fallback, select Auto on both clients. Auto and relay-only do not advertise via mDNS.

Auto and relay-only require an enabled relay. If none are enabled, edit the configuration offline or explicitly launch with `RATHOLE_IROH_PATH_MODE=direct-only rathole` to add or enable one. To disable the last relay, first save Direct only in a session without an override.

If the settings file changes externally or a failed edit cannot be rolled back, the Relays tab shows the running policy and blocks further edits. Dismissing the warning leaves the block in place. Quit and verify or restore `config.toml` before restarting. The saved mode may now enable LAN announcements.

## Alpha release for testers

This guide covers **Rathole v0.1.0-alpha.3**. Before upgrading from alpha.2,
read the [one-way migration notes](#local-account) and close older clients.

Look for **v0.1.0-alpha.3** on [GitHub Releases](https://github.com/Stmol/rathole-p2p-chat/releases).
If the matching archives are not listed yet, use the [source build](#quick-start).
Choose the archive for your platform:

- `universal-apple-darwin` for Intel and Apple Silicon Macs.
- `x86_64-unknown-linux-gnu` for 64-bit Linux.
- `x86_64-pc-windows-msvc` for 64-bit Windows.

No Rust, Cargo, Just, development certificates, or local build environment are
required. Extract the archive and run `rathole` from a terminal because the
application is a terminal user interface. A fresh normal profile stores
separate account and device secrets in the operating-system keychain.
Never share either secret. Press `p` to find your public Nostr ID.

The macOS alpha archive is not notarized. If Gatekeeper blocks the first launch,
try to run the binary once and then allow it in **System Settings → Privacy &
Security → Open Anyway**.

## Requirements

- Stable Rust 1.91 or newer.
- `just` is optional but provides the repository's development shortcuts.
- All contributions use OpenSpec. The npm CLI requires Node.js 22.20.0 or newer.

## Quick start

Install stable Rust and `just`. On macOS, configure a [signing identity](docs/development.md#signed-development-launch-on-macos) first. Launch the development TUI:

```sh
just dev
```

Useful local commands:

```sh
cargo run -- --version
cargo test
just run
just dev
```

`just dev` uses a separate file-backed development identity. For a LAN test
with that identity, run `RATHOLE_IROH_PATH_MODE=direct-only just dev`.
`just run-direct` uses the normal keychain profile by default. On macOS both
commands launch the same verified, signed client. Watch for an incoming
connection prompt on first launch or after a signing change. See the
[diagnostic guide](docs/diagnostics.md#macos-incoming-connection-prompts)
if discovery succeeds but the connection times out.

## Basic controls

- `Tab` / `Shift+Tab`: cycle List, Chat, and Details.
- `1` / `2`: select the Contacts or Relays list tab.
- In normal mode, `p` opens Profile on either tab, regardless of panel focus.
- In Contacts, `f` opens Add friend or resumes search. `d` opens Friend details.
- In Relays, `n` opens Nostr discovery from any panel.
- `j` / `k` or arrow keys: select and scroll in the focused panel.
- `i` or `Enter`: enter chat insert mode; `Esc` returns to normal mode.
- In insert mode, `Enter` sends only the current draft. You can start typing the next one while admission is pending. If the first is refused, it returns to an empty editor. If you have already typed more, `Ctrl+R` switches between the two drafts. Neither is automatically resent.
- `x` opens the context menu for the focused area. In Contacts, **Next device** changes which device you inspect in Details. **Reconnect** and **Remove device** affect only the device shown in the menu. Its local number stays the same while access remains active. Inspection has no effect on message routing. **Remove contact** withdraws access for all of the contact's devices. In Relays, change the mode and manage relays.
- `Ctrl+C` or `q`: quit.

## Documentation

- [Architecture](docs/architecture.md) — runtime layers, identity boundaries, chat flow, recovery, and TUI ownership.
- [Development guide](docs/development.md) — local profiles, repository checks, and OpenSpec workflow.
- [Chat diagnostics](docs/diagnostics.md) — paired-client JSONL collection and correlation.
- [Chat wire protocol](src/protocol/README.md) — strict versioned CBOR contract.
- [Iroh chat transport](src/network/chat/README.md) — connections, streams, bounds, and delivery semantics.
- [Engineering guide](AGENTS.md) — project-wide architecture, security, and contributor rules.

OpenSpec tracks every repository change. See the [development guide](docs/development.md#openspec-workflow) for setup and commands.
