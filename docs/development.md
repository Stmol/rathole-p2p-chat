# Development Guide

This guide covers local development, repository validation and the required OpenSpec workflow. The product overview and quick start are in [`README.md`](../README.md). Engineering and TUI implementation rules are in [`AGENTS.md`](../AGENTS.md).

## Requirements

- Stable Rust with `rust-version = 1.91` or newer.
- A C compiler and archiver for the target platform. Cargo uses the
  `cc` crate to compile SQLite from the source bundled with
  `libsqlite3-sys` through the `rusqlite` bundled feature. On macOS,
  install the Xcode Command Line Tools. The build needs neither a
  system SQLite development package nor the `sqlite3` command.
- `just` for the repository shortcuts; the equivalent `cargo` commands remain available.
- Node.js 22.20.0 or newer for the npm distribution of OpenSpec 2.5.0.

The project has no Node.js runtime dependency. OpenSpec is a development-time planning tool and is not linked into the Rathole binary.

## Run and validate

Run the TUI directly:

```sh
cargo run
```

The repository shortcuts also configure diagnostic log locations:

```sh
just run          # alias: just r
just dev          # alias: just d; build, sign, and run the dev binary
just run-relay    # alias: just rr; force relay-only Iroh paths
just run-direct   # alias: just rd; direct IP with local mDNS announcements
```

### Signed development launch on macOS

`just dev` and `just run-direct` share `just build-client`. On macOS it builds
`target/<host>/debug/rathole` for the tuple from `rustc --print host-tuple`,
signs a private staging copy, verifies the signature
and atomically replaces `target/debug/signed/rathole`. An error stops the
launch. Cargo can rebuild its own binary without modifying a running signed
client. Other platforms run the Cargo binary directly.

`just dev` selects development storage. For direct-only testing with this
profile use `RATHOLE_IROH_PATH_MODE=direct-only just dev`. `just run-direct`
selects direct-only transport and inherits the storage profile, normally the
keychain. Signing identity and chat identity are independent.

`cargo run`, `just run`, `just run-relay` and test executables do not use
this signing step. They may trigger separate firewall prompts after rebuilds.

Create a persistent local code-signing identity in Keychain Access with the
certificate type `Code Signing` and the name `Rathole Local Development`, or
use an existing Apple signing identity. Verify the available identities with:

```sh
security find-identity -v -p codesigning
```

The default certificate name and code-signing identifier can be overridden when
needed:

```sh
APPLE_CODESIGN_IDENTITY="Apple Development: Developer Name (TEAMID)" just dev
RATHOLE_CODESIGN_IDENTIFIER="org.rathole.rathole.dev" just dev
```

Keep the certificate and identifier stable so macOS can recognize the app
across rebuilds. Empty values and ad hoc signing (`-`) are rejected. The
recipe does not grant network access. Check any incoming connection prompt
against the client you launched before allowing it. A pending prompt for
another build can delay the decision. See the
[firewall checks](diagnostics.md#macos-incoming-connection-prompts).

Use the standard repository checks before handing off a change:

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-targets --all-features
```

## Development storage profile

The normal profile stores independent Iroh device and Nostr account secrets in the operating-system keychain. `just dev` sets `RATHOLE_STORAGE_PROFILE=dev`, avoids the OS keychain, and uses a separate file-backed development identity.

The development profile stores its identity and contacts under:

```text
~/.config/rathole/device.key
~/.config/rathole/account.npub
~/.config/rathole/identity.lock
~/.config/rathole/profile.lock
~/.config/rathole/rathole.db
~/.config/rathole/profile-migration.json
~/.config/rathole/dev/config.toml
~/.config/rathole/config.initialized
```

`device.key` contains exactly 32 raw bytes. On Unix it is created with owner-only `0600` permissions. It is intentionally unencrypted. Never copy, share, commit, or synchronize it. Development derives a separate Nostr key in memory using HKDF-SHA256 with no salt and info `rathole/dev/nostr-account/v1`. Anyone with this file controls both development identities. Use disposable accounts only.

For a fresh disposable Unix profile, build first and run the binary with an isolated home. Keep the same `dev_home` for all commands on that profile.

```sh
set -euo pipefail
cargo build --locked --bin rathole
dev_home=$(mktemp -d)
HOME="$dev_home" RATHOLE_STORAGE_PROFILE=dev target/debug/rathole account
HOME="$dev_home" RATHOLE_STORAGE_PROFILE=dev target/debug/rathole invite create
```

Development logs created by `just dev` remain under `target/debug/rathole-logs/`.

Each launch writes two diagnostic files: the application JSONL log and, next to it, the Iroh trace (`.trace.log`) described in [`diagnostics.md`](diagnostics.md). The normal profile uses the platform-specific Rathole data directory for contacts and both log files. The application prints the exact paths before entering the TUI.

## Profile migration and recovery

**The switch to SQLite is one-way.** Stop all older clients before first
use. Opening the TUI or running an identity command such as `rathole account`
can migrate the selected profile. Relay inspection, invitation inspection
and discovery lookup do not start migration. Existing credentials stay in
their original stores. A linked device never uses a local account signer.

The normal data directory is `~/Library/Application Support/org.rathole.Rathole`
on macOS, `$XDG_DATA_HOME/rathole` (default `~/.local/share/rathole`) on
Linux and `%LOCALAPPDATA%\rathole\Rathole\data` on Windows. Development
uses the directory above. On Unix Rathole restricts an owner-controlled
legacy directory such as mode `0755` to `0700`. It rejects shared writable
directories and linked migration files. New database and backup files
use mode `0600`.

1. Rathole validates credentials and public state under both locks.
   When present, it preserves exact copies of `contacts.toml` v1,
   `friends.json` v1 or v2, `roster.json` and the old `account.npub` under
   `legacy-backup/`. A fresh profile has no legacy backup. Keep these
   files private because they reveal who can contact whom.
2. The client reopens `rathole.db.staging`, checks identity and permissions
   against the originals and verifies the installed `rathole.db` again.
   Replacing `account.npub` with the exact text `sqlite-v1` switches
   authority to SQLite. Use `rathole account` to read the npub.
3. Rathole retires the old contact and roster files and keeps
   `profile-migration.json` as a completion record. Keep it and the marker
   with the database. Relay settings and `config.initialized` stay separate.

**Existing SQLite profiles** upgrade once to schema v2. Fresh profiles
start at v2. The `sqlite-v1` marker still records the original switch to
SQLite and stays unchanged. Rathole finishes any interrupted adoption
before upgrading the installed database. Under both locks it verifies
the v1 decisions and credentials, assigns local contact and grant IDs in
one transaction and reopens the database to check the result. Independent
devices stay independent, including those in an old signed roster.

**After interruption**, stop other instances and restart the same current
client with the same profile. For pending devices, repeat the original
`devices request` with the same owner. Recognized stages resume after
verification. If Rathole reports changed sources, conflicting artifacts or
an incomplete database, leave the files in place. Never promote staging
files manually, delete journals or clear markers to force a new import.

If an upgrade error reports an intact v1 database, restarting retries
the upgrade. If the error reports a verified complete v2 database after
an uncertain commit, restarting continues with that database. If neither
state can be verified, keep the profile offline and follow the recovery
instructions below. A v1 client cannot open v2.

**After adoption**, a missing database, inconsistent evidence or lost
credentials stops startup. With all clients stopped, restore only a verified
current, transactionally consistent database snapshot and its matching
`account.npub` and `profile-migration.json` for the same credentials.
Check the account and `rathole devices list` before resuming chat. If
current state cannot be established, keep the profile offline. The
one-time legacy backup omits subsequent withdrawals and removals. An
older snapshot can silently reinstate access. Never copy `device.key` or
an entire profile, or run an older binary against a migrated profile.

## Chat settings and recovery

The normal profile stores `config.toml` in the platform Rathole configuration
directory. Linux uses `$XDG_CONFIG_HOME/rathole` (default
`~/.config/rathole`), macOS uses
`~/Library/Application Support/org.rathole.Rathole` and Windows uses
`%APPDATA%\rathole\Rathole\config`. Development always uses
`~/.config/rathole/dev/config.toml`, regardless of XDG overrides.
The existing profile data directory holds `profile.lock`, the optional
legacy `relays.toml` and the one-byte `config.initialized` marker.
For normal Linux profiles this is `$XDG_DATA_HOME/rathole` (default
`~/.local/share/rathole`). Keep configuration and data roots paired.
Never share one settings file across independent locks.
Use a real settings directory and regular files for the configuration,
legacy settings and marker. Symbolic links are rejected at these paths,
as are hard-linked files on Unix.

On first chat startup, the profile owner imports a complete v2 relay
file if present, otherwise seeds the shipped set. A present v1 settings
file always takes precedence. Startup verifies the saved document before
recording adoption with ASCII `1` and no newline. An interrupted launch
can finish this step on restart. Inspection with `rathole relays` writes
nothing. Edit settings only while stopped. Live saves rewrite the whole
document and discard comments. They sync a temporary file before atomic
replacement and sync its parent on Unix, where new settings directories
use mode `0700` and files use `0600`. A crash after replacement and
before binding makes the visible document the next launch policy.

If settings disappear after adoption, restore a verified current
`config.toml` while stopped. For damaged evidence, restore the verified
marker and matching settings together. Never remove the marker to force
re-import. Losing both files can make a profile look unused. The client
leaves legacy relay bytes untouched. Older clients may read stale relay
choices and cannot safely use a migrated profile.

## Offline invitations

The TUI and commands that change invitations hold an exclusive `profile.lock`
through completion. Identity inspection on a completed profile uses
the shorter `identity.lock`. Migration takes the profile lock first and
the identity lock second.
The application signs locally with the account key and obtains separate
consent from the Iroh device key. The TUI receives only public identifiers.

The database retains the last locally signed public event.
An owner can start without one. When present, it must pass the
bounded canonical event and signature checks and match both the pinned
account and local primary device. Every owner bootstrap checks this
before returning credentials, including TUI startup, account inspection
and invitation acceptance. Expiry limits imports only. Renewal uses the
verified local history even after expiry.

SQLite stores signed events separately from active endpoint grants.
The limits are 256 signed records including removal history and 256
active approved endpoints. The 1 MiB limit applies to legacy
`friends.json` input. Both legacy versions preserve local removals during
import. An accepted roster survives removal of its final active grant.

The invitation is a Rathole-specific NIP-01 event of kind 32187 with one
`d` tag set to `rathole/devices/v1`. Its canonical JSON content binds the
revision (positive Unix issuance seconds), import expiry (seven days later)
and one to eight active devices. The primary is first, followed by
secondaries sorted by peer ID. The optional trailing `revoked` list
contains sorted withdrawn IDs and is omitted when empty. At most 64
distinct secondary IDs can be enrolled, including withdrawals.
Each device signs the UTF-8 bytes of
`rathole/device-consent/v1\n<npub>\n<peer-id>`, using LF separators and no
trailing newline. The consent signature uses lowercase hex. The outer
account signature covers the roster. Renewal within the same second
returns the stored event. A roster mutation waits one second if needed to
advance the revision. Clock rollback fails visibly.

## Testing account discovery

Use isolated development profiles and local services. Plain `ws://` is
restricted to canonical loopback IP literals for testing. Otherwise use
`wss://`. The client accepts one explicit URL and rejects embedded
credentials, empty userinfo and fragments. An at sign in a path or
query is valid, as in `wss://relay.example/@alice` or
`ws://127.0.0.1/?name=a@b`. Each exchange allows ten seconds, 64 inbound
messages and 64 KiB per WebSocket frame and message. A matching EOSE
completes a query. Only a positive OK for the signed event ID confirms
submission. The canonical roster limit remains 16 KiB.

NIP-05 accepts 1–64 lowercase ASCII letters, digits, periods, underscores
and hyphens before the at sign, with no empty dot-separated segment. Use
a public lowercase ASCII DNS domain of up to 253 characters. The HTTPS
client resolves once, pins the checked public addresses, validates the
hostname and ignores proxy settings, redirects and relay hints. It caps
the response at 64 KiB and the operation at ten seconds including DNS.
The add command compares the key against the confirmed npub before any
relay request. A timed-out system resolver can remain blocked in the
background. Discovery waits at most 100 ms for runtime shutdown without
claiming to cancel the operating system call.

Run the local WebSocket and HTTPS suites with

```sh
set -euo pipefail
cargo test --locked --all-features --lib network::nip05
cargo test --locked --all-features --lib discovery
```

The test fixtures bind loopback sockets. An isolated test-only CA and
pinned address exercise HTTPS while preserving certificate and hostname
checks. Production has no test trust override. The application test
publishes to an in-process WebSocket server, checks both lookup routes
and reloads the resulting permission from a disposable profile.

## OpenSpec workflow

Every repository change follows [OpenSpec](https://github.com/Fission-AI/OpenSpec/blob/v2.5.0/docs/workflows.md), including reviews that lead to fixes, documentation and tooling. Use the project root and the `spec-driven` schema. The CLI and generated integrations here were tested with 2.5.0.

Use an existing matching CLI, or install a project-local copy for the current shell:

```sh
npm install --prefix target/openspec-cli-2.5.0 --ignore-scripts --no-fund --no-audit --no-save @fission-ai/openspec@2.5.0
export PATH="$PWD/target/openspec-cli-2.5.0/node_modules/.bin:$PATH"
openspec --version
```

1. Read the relevant main specs and list active changes. Reuse an existing change for related work. Otherwise propose a named change, for example `openspec new change improve-reconnect`.
2. Read `openspec status --change <name> --json` and `openspec instructions <artifact> --change <name> --json`. Write the proposal, capability deltas, applicable design and verifiable tasks in dependency order. For work with no spec-level behavior change, set `skip_specs: true` in the change's `.openspec.yaml` and keep the proposal and tasks.
3. Review scope and compatibility before implementation. Use `openspec instructions apply --change <name> --json`, read its context files, implement and verify each task. Update the artifacts as evidence changes. Mark tasks complete only after verification.
4. Review the diff, run the Rust checks above and exercise affected runtime behavior. Check both the artifact graph and task counts. Validate strictly. Sync related changes in dependency order, preserving unrelated scenarios. Verify each delta in the main specs, archive the completed change under `openspec/changes/archive/` and repeat validation. The archive skill can handle sync inline.
5. Inspect the resulting Git diff. OpenSpec does not stage, commit or publish it. Follow the repository's explicit Git authorization rules.

Check the project before and after the change:

```sh
openspec doctor --json
openspec list --json
openspec list --specs --json
openspec validate --all --strict --no-interactive
```

The supported AI-chat entry points are:

| Tool | Propose | Apply | Archive |
| --- | --- | --- | --- |
| Codex | `$openspec-propose` | `$openspec-apply-change` | `$openspec-archive-change` |
| Cursor | `/openspec-propose` | `/openspec-apply-change` | `/openspec-archive-change` |
| Claude Code | `/openspec-propose` | `/openspec-apply-change` | `/openspec-archive-change` |

OpenSpec 2 generates shared project skills in `.agents/skills/` for Codex and Cursor, with relative links in `.claude/skills/`. Keep symlinks intact. The marker `.openspec-target` records all three tools. Restart the IDE after an upgrade to refresh discovery.

Preview upgrades with `openspec update --dry-run --json`, then use `openspec update` to refresh generated files. For initial setup or migration run `openspec init --scope project --tools codex,cursor,claude --profile core --no-animation`. Do not edit generated files by hand.

OpenSpec artifacts do not replace `AGENTS.md`, code review, Rust tests, live network acceptance, or the security rules. The source-of-truth boundary is:

- `AGENTS.md` for project-wide engineering and security rules;
- relevant `openspec/specs/` and active change artifacts for approved capability requirements and decisions;
- module README files and `docs/` for stable technical and operational documentation;
- `README.md` for orientation and quick start.
