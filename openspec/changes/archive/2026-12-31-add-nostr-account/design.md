# Design

## Context

The application already bootstraps an Iroh key before opening the terminal. The dev profile uses device.key and the default profile uses keyring. Neither profile records account continuity today.

## Goals / Non-Goals

One bootstrap path supplies the same public account to CLI and TUI. Keep signing keys out of presentation, logs, network sessions and public storage. No external signer, recovery, invitation, relay or contact changes.

## Decisions

- Use the rust-nostr protocol crate with minimal compatible features for key generation, validation and NIP-19. Represent the account by a validated public type separate from PeerId. Keep the existing Iroh secret solely for transport in production.
- Store a fresh random production key under a separate account name in the current keychain service. Use zeroizing byte buffers and redact invalid secret input. For development only, use RustCrypto HKDF-SHA256 with no salt and info `rathole/dev/nostr-account/v1` to derive 32 bytes from device.key. Reject invalid scalars. This avoids raw key reuse and another development secret file.
- Hold an exclusive std file lock in the profile directory for the entire identity bootstrap, including device creation. Release by scope on every return. A check followed by an unlocked keychain write could replace a concurrent account.
- Sync the temporary development device key before installing it without replacement. On Unix, sync its parent directory after installation. Propagate any I/O failure before creating the public account marker so a crash cannot leave a durable pin for an unsynced key.
- Pin the canonical lowercase npub in account.npub as exact ASCII without whitespace. Read a bounded size and validate before generation. Reject a missing device key in either profile when pinned to prevent unintended endpoint rotation. Reuse an existing credential even without a marker so an interrupted first run is recoverable. Install the marker only after secret persistence, via a synced same-directory temporary file and atomic installation, syncing the parent on Unix.
- Keep existing identity and peer-copy actions compatible. Add an offline account subcommand and make the full account available via the TUI identity view on subsequent starts too. Only typed public data crosses into the TUI.

## Risks / Trade-offs

- Development device loss or exposure also affects the derived account → document this coupling and fail on unexpected key loss.
- An npub cannot restore a lost secret → do not claim recovery. Deletion of both marker and secret is indistinguishable from first use.
- A local marker detects mismatches, not coordinated malicious replacement → keep production secrets in OS custody.

## Migration Plan

Initialise lazily on the first real launch or account command. Old binaries ignore the new entry and marker. Preserve both on rollback. Explain explicit development reset and the consequences for the account.
