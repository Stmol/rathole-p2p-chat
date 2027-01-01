# Design

## Context

`src/application.rs` chooses mode twice and treats an empty result from `TomlRelayRepository` as missing. The repository drops the loaded built-in revision, sorts and deduplicates on write, and flushes before replacement. In `src/application/chat_session.rs` only relay changes have a persistence and rollback path. Both mode and relay changes already bind a replacement before retiring the old endpoint. The TUI owns neither the profile lock nor filesystem access.

## Goals / Non-Goals

Give inspection, startup and the existing edit path one validated policy and a precise failure model. Keep the current profile lock lifetime and the separation between saved preferences and observed network state. Do not add a general settings framework, background reload, new switches, a database dependency or a second set of relay controls. Other commands, including explicit Nostr operations and account inspection, stay independent of chat configuration.

## Decisions

### Resolve profile and paths once

Retain `StorageProfile` selection from the environment, defaulting to keychain. Use [directories 6.0.0](https://docs.rs/directories/6.0.0/directories/struct.ProjectDirs.html#method.config_dir) with the existing organization and application names. Normal settings live in `ProjectDirs::config_dir()/config.toml`, including XDG configuration on Linux and `~/Library/Application Support/org.rathole.Rathole/config.toml` on macOS. Leave data, diagnostics and locks at their current paths. In development use `~/.config/rathole/dev/config.toml` even with custom XDG variables. Placing it beside `device.key` would share normal Linux preferences. Resolve legacy settings and adoption evidence relative to the selected data directory.

### Use one complete schema

Valid example with a deliberately disabled built-in and a user relay (illustrative addresses only).

```toml
version = 1

[network]
mode = "auto"

[network.iroh]
built_in_version = 1
relays = [
    { url = "https://use1-1.relay.n0.iroh.link.", source = "built_in", enabled = false },
    { url = "https://relay.example.org", source = "user", enabled = true }
]
```

Use locked TOML 0.9.12 and [Serde's strict container attribute](https://serde.rs/container-attrs.html#deny_unknown_fields) on all tables including rows. Keep legacy decoding read-only with its own version and reuse the validated relay policy. Reject controls before URL normalization. Use the existing public relay parser for HTTP(S) and WS(S) host and sensitive-component checks, and compare parsed identities across all rows. Reject duplicates before any write. Preserve original URL text, order, provenance and revision. Distinguish the revision from the file version. Keep Iroh runtime objects outside domain values and make validated settings the only input to persistence.

Use one mode vocabulary with source-specific errors. Report safe paths, supported versions, operation, field or row and byte span when available. Never forward a raw TOML error, rejected URL, unknown key text or untrusted control sequence. Treat malformed UTF-8, dangling links and inaccessible paths as errors. Refuse non-regular settings files. Serialize deterministically with the existing TOML writer. A UI save rewrites formatting and drops comments. Document this cost instead of adding a second parser for formatting.

### Keep the saved snapshot distinct from the running mode

Return a typed policy with source (new, legacy or default) and effective mode with override provenance. No CLI option currently sets either preference. Resolve the documented environment mode only when present and reject invalid or non-Unicode values. Keep log paths, trace filters and profile selection in their existing environment paths. A temporary launch must never change the saved default. `rathole relays` uses the same resolution without taking a mutating lock or creating any files.

Separate structural validity from bind eligibility. Even a legacy empty array is intentional policy. Automatically selecting direct-only would enable multicast without consent. Inspect the complete list and reject a relay-dependent launch without an enabled row before binding. Explain how to edit the file or launch explicitly with direct-only. Under an override, mode changes remain temporary and the Relays tab must say so. If disabling the last relay would invalidate the saved mode on a future launch, refuse that live edit too and explain how to persist direct-only first. Disclose recurring LAN advertisement before saving direct-only, including public peer ID, local addresses and UDP port.

Keep the existing transport policy in `src/network/chat/transport.rs`. With Iroh 1.7.0, `RelayMode::custom` selects home relay candidates from enabled rows. The `N0` preset retains [address lookup](https://docs.iroh.computer/about/faq#how-can-i-control-which-relay-servers-iroh-connects-to). If Alice disables X but Bob uses X as his home relay, Alice's client may still learn X through `AddressLookup` and connect to it to reach Bob. Direct-only uses `N0DisableRelay` with local multicast discovery. It disables chat relaying without restricting all traffic to the LAN.

### Serialize durable edits and endpoint replacement

Replace the relay-only write interface. One application operation handles both existing effects and publishes actual results through `UiCommand`. Under the profile lock, derive the proposed saved and effective policies, validate both, and skip unchanged writes. Refuse stale edits if the file no longer matches the loaded bytes. Reuse `storage::write_public` with a private settings directory and owner-only temporary file (0600 on Unix). Sync newly created directory entries on Unix as well. [tempfile 3.27.0](https://docs.rs/tempfile/3.27.0/tempfile/struct.NamedTempFile.html#method.persist) provides same-directory replacement. Explicit file sync before replacement and parent sync on Unix after replacement provide the existing public-document durability policy. Do not claim directory durability elsewhere.

| Outcome | Action |
| --- | --- |
| Failure before replacement | Keep the prior file, endpoint and UI. Report the operation and cause. |
| Replacement visible but parent sync failed | Handle `ParentSyncError` distinctly. Verify the visible candidate, retry sync and report the incident. Stop safely on unresolved uncertainty before attempting a new bind. |
| Candidate persisted or temporary mode selected | Rebuild with the same device identity and contact grants. Preserve existing session recovery, receipt correlation and the ban on retrying uncertain messages. |
| Bind failed | Keep the prior endpoint. For a saved change restore the previous complete bytes through the durable writer after checking that the candidate is still current. Report both failures if restoration fails, block edits and require recovery before continuing. |
| Swap succeeded | Publish the actual active state. A previous endpoint shutdown error remains a visible cleanup failure without rollback. |

Saving first keeps a refused write from initiating network activity. A crash between save and bind makes the complete visible document the next launch policy. Filesystem replacement cannot be atomic with endpoint startup.

## Risks / Trade-offs

- Stale legacy settings after loss of the new file → record successful initialization separately in the locked profile data directory. A missing file after initialization requires recovery. Deleting all evidence is indistinguishable from first use.
- Concurrent hand editing → require editing while stopped. Snapshot comparison catches prior changes but cannot exclude an uncooperative writer racing replacement. Use the existing single profile writer and avoid sharing a configuration directory between independent data roots.
- Persisting direct-only extends multicast exposure → disclose persistence explicitly. A temporary test launch remains temporary.
- Unsupported downgrade → previous binaries can use old relay choices. Never run both generations against the same active profile.

## Migration Plan

1. Check the data directory for `config.initialized` (exact ASCII byte `1`, no newline). Both inspection and startup reject malformed or unreadable evidence even when settings exist. Startup holds `profile.lock` throughout. Reject a marker without settings.
2. Always validate a present `config.toml` and ignore legacy data in that case. Only when both settings and marker are absent consume exactly the current v2 legacy schema or seed from `built_in_relays()` and its revision if legacy settings are absent too. No migration from unsupported internal versions.
3. Persist the complete new document if absent, reopen and compare the policy, then durably write the marker once before live use or edits. The marker contains no settings. A restart before replacement retries from the same source. A restart after replacement validates and syncs the visible file before completing any missing marker. Preserve legacy bytes untouched. Read-only inspection never advances these steps.
4. After adoption restore a verified current configuration while stopped if recovery is needed. Never automatically restore old relay choices, remove the marker or dual-write for older binaries. Before an intentional downgrade, separately reconcile legacy relay choices and launch mode offline. Application data import in stage 03 must respect this authority and leave it intact.
