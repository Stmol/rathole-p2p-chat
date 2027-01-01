# Rathole

Peer-to-peer text chat in your terminal. Exchange signed invitations privately or find friends through Nostr. Both people need to be online. Chat history disappears when you quit.

![Demo chat with contacts, delivery status and device details](docs/screenshots/chat.png)

## Quick start

Download **v0.1.0-alpha.3** from [GitHub Releases](https://github.com/Stmol/rathole-p2p-chat/releases), extract the archive and put the executable on your `PATH`.

| Platform | Archive ending |
| --- | --- |
| macOS (Apple Silicon and Intel) | `universal-apple-darwin.tar.gz` |
| Linux (x86-64, glibc) | `x86_64-unknown-linux-gnu.tar.gz` |
| Windows (x86-64) | `x86_64-pc-windows-msvc.zip` |

The macOS build is unnotarized.

### Start a chat

Both people follow these steps. **Publishing a device list publicly links your Nostr ID to your current and withdrawn device IDs.** To avoid that, use [private invitations](#can-we-chat-without-publishing).

1. Run `rathole` in a terminal. The app creates your account. Save a private display name or press `Esc` to skip.
2. Press `2` then `n` for **Nostr discovery**. Choose the same relay as your friend. Enable **Search** (`s`) and **Publish** (`p`). Review and confirm each change.
3. Close the menu with `Esc`. Press `p` for **Profile**. Choose **Publish profile** → **Device list**, select the relay and confirm publication. You can leave **Public name** off.
4. In **Profile**, choose **Copy Nostr ID**. Exchange IDs with your friend.
5. Press `Esc`, then `1` and `f` for **Add friend**. Paste their ID, press `Enter`, review the destinations and start the lookup.
6. Verify the full `npub` with your friend over a separate trusted channel. Review every device with `PgDn`, then press `y` to approve.
7. Once you've both approved each other, select your friend, press `i`, type a message and press `Enter` to send.

<details>
<summary>Show Nostr discovery and profile screens</summary>

**Nostr discovery** · `2` then `n`

![Search and publication permissions for each Nostr relay](docs/screenshots/discovery.png)

**Profile** · `p`

![Profile menu with Copy Nostr ID and Publish profile](docs/screenshots/profile.png)

</details>

## How it works

- **Identity.** Your Nostr account signs a list of your devices. Each device has its own Iroh ID. You decide which friends and devices can reach you.
- **Connection.** Iroh connects over QUIC, directly when possible or through a relay. Rathole reconnects automatically after a disconnect.
- **Delivery.** Each message goes to one connected device. All approved devices for a friend share one conversation on your screen. History and drafts stay in memory on this machine.

| Action | Keys in normal mode |
| --- | --- |
| Open your profile | `p` |
| Find a friend | `1` then `f` |
| View friend details | `1` then `d` |
| Configure Nostr discovery | `2` then `n` |
| Switch panels or move through a list | `Tab` or arrow keys |
| Open the context menu | `x` |
| Leave the editor, then quit | `Esc` then `q` |

## Feature map

### Available now

- [x] Create a Nostr account automatically on first launch.
- [x] Exchange signed invitations from the command line without publishing your device list.
- [x] Publish your name and device list separately from your primary device, on relays you choose.
- [x] Find friends by public name, Nostr ID or NIP-05 address.
- [x] Set private aliases and opt into daily checks for changes to friends' public names.
- [x] Link or revoke devices from the command line. Each friend must accept the updated device list for changes to take effect on their side.
- [x] See messages from a friend's approved devices in one conversation on this device.
- [x] Check delivery status and reconnect automatically after a dropped connection.
- [x] Configure chat relays separately from Nostr search and publication.

### Proposed features

- [ ] Keep chat history on this device after you quit.
- [ ] Search saved messages by text.
- [ ] Review changes to your contacts over time.
- [ ] Choose which contacts can see when you're online.

## FAQ

### Can we chat without publishing?

Yes. Close the app and run `rathole invite --help` for private invitations. Exchange signed files both ways, inspect each invitation and verify the full `npub` independently before accepting. Anyone with the file can see the account and device IDs.

### Can I find someone by name?

Yes. Search by public name, Nostr ID or NIP-05 address. Search relays see your IP and query. Names can repeat, so verify the full `npub` before approving a signed device list.

### Why does chat say Connected if I can't send?

A connection confirms a network handshake. Both sides still need to approve each other.

### What do the delivery labels mean?

`Delivered` means the remote app accepted the message. There are no read receipts. With `Unconfirmed`, your friend may have received it. Rathole never retries that message automatically.

### How do I revoke a device?

On your primary device, run `rathole devices list` to find the secondary device ID. Replace `DEVICE_ID` below with that ID.

```sh
rathole devices revoke DEVICE_ID > updated.json
```

Share the file privately. Each friend must accept it for the change to take effect on their installation.

## Technologies

| Component | Technology |
| --- | --- |
| Runtime | Rust 2024, Tokio |
| Terminal interface | Ratatui, Crossterm |
| Accounts and discovery | Nostr, NIP-05 |
| [Chat transport](src/network/chat/README.md) and [wire format](src/protocol/README.md) | Iroh, QUIC, CBOR |
| Contacts and settings | SQLite, TOML |

[Development guide](docs/development.md) · [Architecture](docs/architecture.md) · [Diagnostics](docs/diagnostics.md) · [Changelog](CHANGELOG.md)
