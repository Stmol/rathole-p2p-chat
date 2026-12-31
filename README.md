# Rathole

Rathole is a decentralised communication foundation for exchanging useful payloads such as messages and files. It is intentionally not a replacement for a feature-complete consumer messenger: its priorities are independent operation, extensibility, and compatibility with multiple clients.

The first client is a Rust terminal application. Future compatible clients may be TUI, web, native desktop, and mobile applications.

## Current MVP

- The Rust TUI uses this installation's Iroh `EndpointId` as its displayed peer ID.
- Contacts are local and one-way. Adding a contact stores an ID locally; it does not prove that the peer is online or reachable.
- Two running clients can exchange 1:1 text online through the Iroh chat transport.
- Each contact session reconnects on its own. A failed connection attempt or a lost connection schedules a bounded, jittered retry, and the session recovers without a restart once the peer becomes reachable again.
- The Relays tab controls the transport mode and saved relay list. Changing either rebuilds the endpoint with the same peer ID and re-establishes contact sessions. The runtime mode lasts until exit. Startup uses `RATHOLE_IROH_PATH_MODE` or defaults to `auto`.
- `Delivered` means the remote Rathole runtime accepted the message. It is not a read receipt and does not make the message durable.
- `Unconfirmed` means no valid receipt arrived. The other person may still see the text. Rathole never resends it automatically.
- Messages, drafts, delivery states, unread counts, and connection state are in memory and disappear on restart. There is no offline delivery, re-delivery of messages with unknown outcomes, durable history, presence, multi-device sync, user account, or file transfer yet.
- The normal profile stores the device secret in the operating-system keychain. Never copy or share that secret; use `just dev` for local testing.

### Transport modes

The built-in relay set is bootstrap configuration, not an authority. The public relays operated by n0 are intended for development and testing; a production deployment should configure its own relays from the Relays tab.

Relay configuration is public. Use an HTTP(S) or WebSocket URL with a host and an optional public path. Credentials, queries and fragments are rejected, including in stored entries. Remove those components from existing relay settings before starting the new client.

- `auto` — relays plus direct peer-to-peer paths. Iroh picks the best usable path and falls back to a relay. This is the default.
- `relay-only` — direct IP transports are removed, so all traffic goes through a relay and hole punching is disabled.
- `direct-only` disables relays and enables local mDNS discovery. Other devices on the multicast network can see the public peer ID, local addresses and UDP port, including devices outside your contacts. Discovery does not grant chat access. A firewall, a network filter or multicast isolation can prevent a direct connection. For relay fallback, select Auto on both clients. Auto and relay-only do not advertise via mDNS.

## Alpha release for testers

Download the alpha release archive from [GitHub Releases](https://github.com/Stmol/ratrole-p2p-chat/releases).

For `v0.1.0-alpha.1`, choose the archive for your platform:

- `universal-apple-darwin` for Intel and Apple Silicon Macs.
- `x86_64-unknown-linux-gnu` for 64-bit Linux.
- `x86_64-pc-windows-msvc` for 64-bit Windows.

No Rust, Cargo, Just, development certificates, or local build environment are
required. Extract the archive and run `rathole` from a terminal because the
application is a terminal user interface. On the first launch, Rathole creates
and stores a device identity in the operating-system Keychain. Share only your
public Peer ID with the other tester; never share the device secret.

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
- `j` / `k` or arrow keys: select and scroll in the focused panel.
- `i` or `Enter`: enter chat insert mode; `Esc` returns to normal mode.
- In insert mode, `Enter` sends only the current draft. You can start typing the next one while admission is pending. If the first is refused, it returns to an empty editor. If you have already typed more, `Ctrl+R` switches between the two drafts. Neither is automatically resent.
- `x` opens the context menu for the focused area. Contacts offers Reconnect even for a connected peer when a path appears stuck. Relays lets you change the mode and manage relays.
- `Ctrl+C` or `q`: quit.

## Documentation

- [Architecture](docs/architecture.md) — runtime layers, identity boundaries, chat flow, recovery, and TUI ownership.
- [Development guide](docs/development.md) — local profiles, repository checks, and OpenSpec workflow.
- [Chat diagnostics](docs/diagnostics.md) — paired-client JSONL collection and correlation.
- [Chat wire protocol](src/protocol/README.md) — strict versioned CBOR contract.
- [Iroh chat transport](src/network/chat/README.md) — connections, streams, bounds, and delivery semantics.
- [Engineering guide](AGENTS.md) — project-wide architecture, security, and contributor rules.

OpenSpec tracks every repository change. See the [development guide](docs/development.md#openspec-workflow) for setup and commands.
