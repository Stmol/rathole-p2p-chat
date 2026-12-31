# Development Guide

This guide covers local development, repository validation and the required OpenSpec workflow. The product overview and quick start are in [`README.md`](../README.md). Engineering and TUI implementation rules are in [`AGENTS.md`](../AGENTS.md).

## Requirements

- Stable Rust with `rust-version = 1.91` or newer.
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
```

### Signed development launch on macOS

`just dev` is the normal local development command. It builds
`target/debug/rathole`, signs it, and starts the same file with the file-backed
development identity. Signing prevents macOS from treating every rebuilt
debug executable as a new network process because its code hash changes.

The direct `cargo run` and `just run` commands remain raw Cargo launches. Use
`just dev` for routine local iteration with the macOS Application Firewall or
LuLu enabled.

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

Approve the first signed `just dev` run in the macOS firewall and create the
matching allow rule in LuLu. Keep the signing certificate and identifier stable
across rebuilds; do not replace this with an ad hoc `codesign --sign -`
signature, because that does not provide a persistent code-signing identity.

Use the standard repository checks before handing off a change:

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-targets --all-features
```

## Development storage profile

The normal profile uses the operating-system keychain for the device secret. `just dev` sets `RATHOLE_STORAGE_PROFILE=dev`, avoids the OS keychain, and uses a separate file-backed development identity.

The development profile stores its identity and contacts under:

```text
~/.config/rathole/device.key
~/.config/rathole/contacts.toml
```

`device.key` contains exactly 32 raw bytes. On Unix it is created with owner-only `0600` permissions. It is intentionally not encrypted: never copy, share, commit, or synchronize it. Deleting the file creates a new development peer ID. Development logs created by `just dev` remain under `target/debug/rathole-logs/`.

Each launch writes two diagnostic files: the application JSONL log and, next to it, the Iroh trace (`.trace.log`) described in [`diagnostics.md`](diagnostics.md). The normal profile uses the platform-specific Rathole data directory for contacts and both log files. The application prints the exact paths before entering the TUI.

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
