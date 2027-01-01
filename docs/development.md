# Development Guide

This guide covers local development, repository validation and OpenSpec for major features. The product overview and quick start are in [`README.md`](../README.md). Engineering and TUI implementation rules are in [`AGENTS.md`](../AGENTS.md).

## Requirements

- Stable Rust with `rust-version = 1.91` or newer.
- A C compiler and archiver for the target platform. Cargo uses the
  `cc` crate to compile SQLite from the source bundled with
  `libsqlite3-sys` through the `rusqlite` bundled feature. On macOS,
  install the Xcode Command Line Tools. The build needs neither a
  system SQLite development package nor the `sqlite3` command.
- `just` for the repository shortcuts; the equivalent `cargo` commands remain available.
- Only for OpenSpec via npm, use Node.js 22.20.0 or newer with OpenSpec 2.5.0.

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

Interactive startup keeps file paths off the terminal. For a direct launch, look in the selected profile's `logs/` directory for the newest `rathole-*.jsonl` file and its matching `.trace.log` Iroh trace. See [diagnostics](diagnostics.md#log-files) for explicit file selection and paired runs.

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
2. The client builds the database in a private `.rathole-import-*`
   directory inside the profile. Only a committed and closed database moves
   to `rathole.db.staging`. A crash can leave a private scratch directory
   containing public profile data. Restart ignores it and checks the original
   migration evidence. Never promote or share those files.
   The client reopens `rathole.db.staging`, checks identity and permissions
   against the originals and verifies the installed `rathole.db` again.
   Replacing `account.npub` with the exact text `sqlite-v1` switches
   authority to SQLite. Use `rathole account` to read the npub.
3. Rathole retires the old contact and roster files and keeps
   `profile-migration.json` as a completion record. Keep it and the marker
   with the database. Relay settings and `config.initialized` stay separate.

**Existing SQLite profiles** upgrade to schema v5. Fresh profiles
start at v5. The `sqlite-v1` marker still records the original switch to
SQLite and stays unchanged. Rathole finishes any interrupted adoption
before upgrading the installed database. Under both locks it verifies the
old schema, decisions and credentials. It assigns local contact and grant
IDs for v1 or preserves every existing ID, counter and alias. Upgrading
v1 or v2 creates empty discovery history. Upgrading v3 or v4 preserves
signed evidence and address bindings. A v4 local name stays private.
Earlier versions start with no name.

The upgrade works offline and leaves relay settings and credentials intact.
Only existing device list consent carries over to kind 32187, with the
exact signed bytes, disabled destinations, attempts, acknowledgements
and retry timing. Stopped publication stays stopped. Kind 0 publication
and background refresh start off, even if a signed address proof exists.
The profile cache and scheduled checks start empty.
Rathole reopens the database and compares the complete result before use.
Independent devices stay independent, including those in an old signed
roster. The settings file upgrades independently.

The display name is local to this profile. It is not a verified address and
never enters a roster, shared identifier or chat frame. Owner and linked
devices can save a nonblank name of up to 128 UTF-8 bytes. The client
rejects control characters, line separators, bidirectional controls and
recognisable Nostr secret prefixes. A successful `devices request` that
switches a clean owner to a pending role clears the former account's name
atomically. Pending devices stay unnamed until linked and renamed locally.

**After interruption**, stop other instances and restart the same current
client with the same profile. For pending devices, repeat the original
`devices request` with the same owner. Recognized stages resume after
verification. If Rathole reports changed sources, conflicting artifacts or
an incomplete database, leave the files in place. Never promote staging
files manually, delete journals or clear markers to force a new import.

If an upgrade error reports an intact v1–v4 database, restarting retries
the upgrade. If the error reports a verified complete v5 database after
an uncertain commit, restarting continues with that database. If neither
state can be verified, keep the profile offline and follow the recovery
instructions below. Clients limited to v4 or earlier cannot open v5.

**After adoption**, a missing database, inconsistent evidence or lost
credentials stops startup. With all clients stopped, restore only a verified
current, transactionally consistent database snapshot and its matching
`account.npub` and `profile-migration.json` for the same credentials.
Check the account and `rathole devices list` before resuming chat. If
current state cannot be established, keep the profile offline. The
one-time legacy backup omits subsequent withdrawals and removals. An
older snapshot can silently reinstate access or publication consent.
Never copy `device.key` or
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
On Unix the settings directory and files must belong to the current user
and deny writes to group and others. Inspection rejects unsafe settings
without changing permissions. Check ownership and access while stopped.

On first chat startup, the profile owner imports a complete legacy
`relays.toml` v2 if present, otherwise seeds the shipped set. A present
`config.toml` always takes precedence. Inspection previews a strict v1
configuration with the initial Nostr preferences in memory. Under the
profile lock, adoption atomically upgrades v1 to v2, preserving the saved
Iroh policy and any existing marker. Restart resumes from the visible
version. Older clients cannot read v2. Startup verifies the saved document before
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

### Nostr preferences

Version 2 requires a separate `network.nostr` table with a byte-sized
`built_in_version` and up to eight unique root URLs, including disabled
rows. An empty array disables configured discovery. The following example
uses a single local test relay.

```toml
[network.nostr]
built_in_version = 1
relays = [
  { url = "ws://127.0.0.1:7777", source = "user", search = true, publish = false }
]
```

Each row requires a source (`built_in` or `user`) and two independent
booleans. A search discloses the requested public key to the selected
operators. Setting `publish` makes a relay eligible for separate owner
approval. Neither flag approves sharing its URL. Only WSS or literal
loopback WS is allowed. Omit credentials, paths, query and fragment.
Explicitly configured private destinations are allowed. Existing v2 lists
are never supplemented with shipped defaults. Iroh edits preserve them.

The Relays editor adds user Nostr rows with both flags off. Removing a
destination or disabling publication eligibility cancels affected work
and withdraws its approval in SQLite before replacing the settings file.
If the restriction fails and the original decisions are verified, the
file stays unchanged and existing approval can still permit retries.
Check Profile and stop publication there if required.
If the withdrawal commits but file replacement fails, the old row may
still appear eligible. Fresh approval is required even after restarting,
re-enabling or re-adding that relay. Do not restore an older database to
undo a settings edit. Previously transmitted copies may remain remote.

If parent sync fails after replacement, the writer verifies the visible
bytes and retries sync once. A successful retry reports a warning.
Unresolved durability or unverifiable permissions stop the session.
Keep the profile offline, inspect the settings and follow the database
recovery procedure above before resuming. After restart check Profile
for the durable approvals separately from the flags in Relays.

Initial account lookup uses `wss://relay.primal.net/`, `wss://relay.snort.social/`
and `wss://relay.nostr.net/`. Each completed one public-example query
without a roster. Only Primal previously acknowledged publication and
returned actual signed rosters on two Macs. It is the only initial
publication candidate. Publication starts off. These observations do
not predict availability. Startup does no probing.

The application accepts a canonical bare npub or a lowercase NIP-19
nprofile up to 4096 bytes within the codec's Bech32 limit. The supported
profile has one leading public key and up to eight distinct ASCII WSS
root hints. Fields must round-trip exactly through the codec. Unknown,
malformed, private or routed fields reject the profile. Parsing makes no
network requests. Additional hints need request-specific approval and
public DNS checks. Sharing defaults to the bare npub. Preparing an
optional profile checks DNS for the explicitly selected hints only.
Approval must match the previewed account and ordered selection.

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

## Profile-backed discovery

### Public name search

In Contacts, `f` opens Add friend or resumes the current search.
The single field masks input until submission. The offline preview
identifies the validated method even for an nprofile with no extra hints.
Public keys, nprofiles and addresses use their direct parsers. Invalid
identifiers never fall back to text search. A name must meet the public
label restrictions below.
The preview shows the text and all available recipients. Select one to
eight explicitly before dispatch. All choices start unchecked on each
request. Index operators learn the query and the connecting IP address.

The optional `wss://relay.ditto.pub/` route uses public DNS checks and
never changes ordinary search, sharing, daily checks or publication
settings. A saved Ditto row takes precedence, including Search off.
With no ordinary destinations, a separately approved index can still
return candidates. Enable an ordinary search relay before device lookup.

Each selected source receives a [NIP-50](https://github.com/nostr-protocol/nips/blob/master/50.md)
kind 0 search with limit 20. The same per-connection bounds and shared
ten-second deadline apply as for account lookup. The client groups signed
results by author, checks completion of the unique latest event, rejects
stale versions against local evidence and matches the literal query in
`name` or `display_name` using [Unicode simple case folding](https://docs.rs/regex/latest/regex/struct.RegexBuilder.html#method.unicode).
The first
20 matches in public key order stay in memory. An empty result says
nothing about other relays. Publication to one operator gives no assurance
that a separate index will receive the profile. To bypass the index,
close the result and reopen Add friend with a trusted ID or address.
Each request needs its own review.

Select a candidate to review a second request by key. Ordinary search
relays receive profile and device requests. A separate index can receive
the key for a profile-only read after additional consent. The client
reserves evidence capacity for both kinds, including that extra request,
and warns about changed or unconfirmed names. A valid roster is required
for approval. Compare the full npub independently with the friend before
confirming any permission change. Names and signatures alone cannot
confirm which person controls an account.

### Account lookup

The application previews configured search destinations and any additional
approved hints before dispatch. Previewing a hint performs no DNS lookup.
Only public WSS root names qualify. The connector checks every DNS answer,
connects to a checked address and keeps the original TLS hostname. Each
selected operator learns the queried public key. An address search also
discloses the local name to its domain over HTTPS.

The detached search holds no database transaction. Concurrent roster
subscriptions and optional kind 0 subscriptions share one ten-second
deadline with HTTPS and DNS. Results distinguish complete, empty, unavailable,
incomplete and invalid subscriptions. Cancellation closes sockets and
invalidates pending reviews. The contact book applies current results under
the profile lock. It requires matching EOSE for each winning event and
rejects conflicting latest signatures, invalid signed state and any roster
that drops a known withdrawal. An identical complete copy can confirm an
event seen on an interrupted subscription. No result guarantees global
freshness.

SQLite keeps the latest authenticated events, competing IDs and necessary
predecessors separately from grants. The profile limit is 2,048 evidence
rows. Before network access the client checks for 64 free rows per selected
subscription so even conflicting responses fit. An eight-relay search
for both event kinds requires 1,024 free rows. If only the roster set
fits, direct key lookup omits the optional name request and reports it.
Address lookup requires both sets before contacting the domain.
Explicit approvals, conversions and device
link updates check retained roster history. Discovery alone never unlinks
a device. Named approvals check signed profile history.
A storage failure or exceeded limit prevents review. Never delete
evidence to bypass a conflict. Obtain a newer, consistent signed event.
An address binding retains its signed profile and belongs only to an active
verified contact. A failed refresh leaves the association unverified. A
changed HTTPS assignment removes it without querying the replacement key.
Removing the last grant clears the association. The verified badge lasts
only for the current session. A stored address starts unverified after
restart. Dispatching an address recheck clears the badge even if the
request is later cancelled. Only a matching HTTPS assignment and a
confirmed signed profile restore it. Entering a bound address in Add
friend also rechecks it against its original account. Reassignment
warnings identify the original address and contact number. A new search
is required to look up the replacement. Refreshing the name and devices
uses the pinned npub and never consults the address domain. A signed
successor that drops or changes the address clears its current badge.

An interactive key search asks the selected relays for kind 0 alongside
the roster. A missing or unusable name leaves a valid roster reviewable.
Public labels must be nonblank and at most 128 UTF-8 bytes, without
terminal controls, directional formatting or embedded keys. The reader
accepts a display name without a handle or address. A confirmed newer
profile without labels clears a cached name. No contact list is scanned
for names on upgrade.

Search alone cannot grant access or restore a removed endpoint. The TUI
retains a single review for explicit confirmation. For NIP-05, compare
the entire npub independently first. Cancelling, changing permissions or
changing search policy invalidates the review. A profile write can also
make the reviewed snapshot obsolete. Search again to review the current
state. Approving an address stores it together with the permissions.
Neither approval nor a local alias edit starts publication.

### Friend name checks

**Check name once** in Friend details previews the pinned account and all
enabled search relays. **Choose daily name checks** in Profile requires
separate approval on each primary or linked device. Each selected operator
can observe the client's IP and the public keys of all current and future
active account friends. Both paths request kind 0 only, without hints,
address lookups or device lists. Each relay needs 64 free evidence rows.

With daily permission the first check is due immediately. Chat checks
one eligible account at a time, yielding to user requests and reviews.
A confirmed profile or an empty result from every selected relay schedules
another check in 24 hours. The first failure schedules a retry in one hour.
Consecutive failures defer each check by 24 hours. Restart respects these
times. A missed check runs once when eligible. A profile confirmed by
**Check name once**, **Refresh name and devices** or **Recheck address**
also satisfies the daily check. Without daily consent these actions
create no schedule.
An empty or failed check leaves a cached name marked stale. A newer
confirmed profile without names clears it.

Adding a relay never expands consent. Disabling search or removing a
relay withdraws its permission before replacing settings. A failed
replacement can leave a visible search row without daily approval.
Review the actual selection in Profile. **Stop daily name checks** cancels
automatic reads and clears schedules without removing cached profiles,
permissions or publication decisions. Earlier disclosures can remain
with the operators. A failed schedule write pauses automatic work.
Check storage and settings before restarting. An unverifiable commit
requires the profile recovery procedure above.

### Publication and recovery

An unnamed installation offers **Save privately** or `Esc` to skip.
The optional **Publish profile** route from setup starts with a local
save and opens the same choices as **Publish profile** in Profile.
Use that action for initial sends, edits and renewal. Linked installations
can inspect their local name and owner npub offline. They cannot see the
primary's publication state.

The primary can review a public name, the device list or both. Each starts
unchecked with its own destination selection and retries off. The local
name can seed a separate public draft. Saving a local name, issuing a
private invitation or changing membership never queues a publication.
Others can retain copies of anything sent, including active and withdrawn
device IDs disclosed by the roster.

To exercise separate destinations, enable publication eligibility for
two local relays. Select a relay supporting profile writes and name
search for **Public name**, and the friend's ordinary lookup relay for
**Device list**. Check signed writes independently from profile reads.
An index can serve existing names while rejecting writes. Neither a
successful read nor a write receipt proves that a new name is indexed.

Before signing a name, Profile shows which operators will learn the
account key. The check queries the union of configured search relays and
selected name destinations. A new profile requires complete empty replies
from every source and at least two distinct sources. For an existing
profile, a complete subscription must confirm the latest known signed
event. A missing source is disclosed. A conflicting, incomplete or invalid
latest version blocks replacement. Rathole changes `display_name`, sets
`name` only if absent, retains other fields and tags and waits for a
strictly newer timestamp. The check cannot rule out changes elsewhere.
If an initial send went unconfirmed and every source completes without
newer or conflicting evidence, review the same name again while its
approval is still active to send the identical signed event. A rename
requires confirmation of the latest profile first. A signed successor
or competing version containing possible key material stops older name
retries without saving the unsafe body.

After Stop or withdrawal, the local cache cannot authorise replay by
itself. Disabling Publish for every approved recipient withdraws this
permission. Re-enabling a relay cannot restore it. A lookup of your own
account also updates Profile if newer or unsafe signed evidence withdraws
the previous approval, even when the lookup fails.
Enable search on an authorised relay holding the latest safe
profile and review again. If no relay received that event, Rathole
cannot recover it from the cache alone. Publish a newer complete safe
profile with another owner client before retrying.

Review the proposed fields, disclosures, recipients and retry decisions
together before confirming. Failed preparation sends neither event.
Choose again to publish only one. Approval records both selected decisions
atomically. Each kind has its own status and stop control, even on a
shared relay. Replacing an event invalidates only its own approval.
Stopping a name keeps the signed self profile for the next comparison.
Only the device list has a seven-day import window. Its final 24 hours
show renewal due. Expiry prevents new roster publication and imports
while existing grants stay in force.

The contact book reserves each attempt in SQLite before connecting. The
detached sender checks owner credentials, the current signed event, relay
eligibility, reservation and time again after the handshake. Only a
committed positive OK for that relay and event confirms an attempt.
It gives no assurance of search visibility. Status
is complete for all confirmations, partial for some and unconfirmed for
none. On a write error the book reopens and verifies the result. A crash
can consume an attempt without recording a confirmation.

The TUI resumes eligible work at startup even when Profile stays closed.
It reserves all due targets of both kinds in one transaction before sending.
A rollback consumes no attempts. An interrupted committed round may consume
an attempt for each reserved target. If Stop fails and the previous approval
is intact, that kind stays paused in this session. Retry Stop before restart.
If the saved roster revision is ahead of the clock, chat and Stop remain
available. Correct the clock and restart to refresh publication status.
With explicit retry consent, the session can retry an interrupted or
transiently failed submission after five seconds, then once more after
30 seconds. A refusal or invalid reply stops retries. Restart preserves
the approved signed bytes, budget and schedule. Changes to a draft cannot
alter a retry. Removing a destination withdraws permission before
the settings write, so even a failed edit can require fresh consent.
Re-enabling a destination never restores that permission. Use Profile to
review and approve publication, check each result, refresh or stop.
Closing Profile cancels pending reviews and leaves authorised work running.

`rathole discover publish --relay <url>` is a separate one-shot operation.
It sends only to the specified URL and stores neither that route nor a
retry job. Only an explicit `--nip05` can also publish a name profile.
That option still requires a matching domain mapping and refuses an
existing profile with a missing or different address. On an empty relay
it can create a minimal NIP-05 event when no profile is known, or reuse
the matching minimal event. A known richer profile requires interactive
review to avoid erasing metadata or sending additional fields or tags
without consent.

## Testing account discovery

Use isolated development profiles and local services. Plain `ws://` is
restricted to canonical loopback IP literals for testing. Otherwise use
`wss://`. The CLI accepts one explicit URL and rejects embedded
credentials, empty userinfo and fragments. An at sign in a path or
query is valid, as in `wss://relay.example/@alice` or
`ws://127.0.0.1/?name=a@b`. Each exchange allows ten seconds, 64 inbound
messages and 64 KiB per WebSocket frame and message. A matching EOSE
completes a query. Only a positive OK for the signed event ID confirms
submission. The canonical roster limit remains 16 KiB.

NIP-05 accepts 1–64 lowercase ASCII letters, digits, periods, underscores
and hyphens before the at sign, with no empty dot-separated segment.
The CLI rejects local names starting with `nsec1` or `ncryptsec1` at
63 characters or longer to avoid disclosing a secret. Profile-backed
search rejects those prefixes at any length. Use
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
cargo test --locked --all-features --lib chat_session::profile::tests::friend
```

The test fixtures bind loopback sockets. An isolated test-only CA and
pinned address exercise HTTPS while preserving certificate and hostname
checks. Production has no test trust override. The application test
publishes to an in-process WebSocket server, checks both lookup routes
and reloads the resulting permission from a disposable profile.

## OpenSpec workflow

Use [OpenSpec](https://github.com/Fission-AI/OpenSpec/blob/v2.5.0/docs/workflows.md) only for major features that substantially change product behavior, architecture or compatibility contracts. Examples include adding durable chat history, redesigning device authorization or introducing a new wire protocol version.

Handle routine work directly. This includes README edits, screenshots, release preparation, formatting, Clippy fixes, tests, tooling, local refactors and bug fixes that restore intended behavior. Update affected documentation and correct existing specs in place. Do not create a proposal, task list or archive for routine work.

Judge the feature as a whole. Reuse its active change for related implementation and review fixes. If a small fix grows into a major feature, start the workflow before implementing the expanded scope. The usual review, testing, security and approval rules apply in either case.

### Planning a major feature

Use the project root and the `spec-driven` schema. The CLI and generated integrations here were tested with 2.5.0.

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
