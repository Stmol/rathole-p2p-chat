# Rathole Development Guide

Engineering rules for agents working in this repository. This file is authoritative for
engineering rules; the README is orientation, and behaviour details live in the module
docs and specs listed below. A decision that must survive the session that made it
belongs in the repository, not in chat.

## Where durable state lives

- `docs/development.md` — local storage profiles, the canonical repository checks, code
  signing, and the OpenSpec workflow. Read it before setting up or running the project.
- `docs/architecture.md` — runtime layers, identity boundaries, chat flow, recovery, and
  TUI ownership.
- `docs/diagnostics.md` — paired-client JSONL collection and correlation.
- `src/protocol/README.md`, `src/network/chat/README.md` — wire protocol and transport
  contracts. Module-level `//!` docs are the contract for the code beside them.
- `openspec/` — capability requirements and design decisions for major features.
- `PLAN.md` — the active work plan and progress notes for the current effort.
- `CHANGELOG.md` — user-visible changes. Add an entry under `## [Unreleased]` for every
  user-visible change; never rewrite a released section.
- `README.md` — product orientation and the current MVP scope.

Do not create scratch SUMMARY/NOTES/PLAN files outside these locations. When a ruling or
plan change arrives mid-session, write it into the relevant document above before
executing it, so the repository alone is enough to act on if the session ends.

## Scope and architecture

- Keep CLI parsing, application orchestration, domain types, storage, network transport, and TUI rendering in separate modules.
- Keep domain types independent from Ratatui, Crossterm, filesystem access, and Iroh runtime objects. `PeerId` is a domain value (`src/domain/identity.rs`), not an Iroh type.
- Keep the strict v1 CBOR protocol in `src/protocol/` independent from Iroh, TUI, storage, and contact domain types.
- The current MVP exposes the local Iroh `EndpointId` as the peer ID; when multi-device identity work is implemented, keep a durable user identity separate from per-device Iroh transport identities.
- Contacts are local and one-way. Presence is not implemented: `Connected` means a completed local QUIC handshake, never remote presence. When presence is implemented, it is shared only with contacts the owner permits.
- The built-in relay set is bootstrap configuration, not a central authority. The public relays operated by n0 are for development and testing; a production deployment configures its own.
- The network layer owns connection recovery for a contact session. While a contact is in the local allowlist and the application is running, the session retries with bounded backoff and does not require a restart or a manual action to reconnect.
- Chat is online-only and in-memory. `Delivered` means the remote runtime accepted the message; it is not a read receipt and not durable storage.
- Never re-send an admitted message whose delivery outcome is unknown. The v1 protocol has no receiver-side deduplication, so a blind resend can duplicate a delivered message. Connection recovery is therefore separate from message delivery.

## TUI component architecture

- Keep `TuiApp` as the application orchestrator: it owns `TuiData`, global panel focus, the selected `UiConfig`, and application status. Only `TuiApp` may mutate data, and it applies `UiCommand` values through `apply_command`.
- Keep local, temporary presentation state in `src/tui/components/state.rs`: selection and tabs in Sidebar, drafts/cursors/transcript scroll in Chat, details scroll in Details, and menu/confirmation selection in Overlay. Do not move this state back into domain types or storage.
- Keep rendering side-effect free. `render_*` components receive typed props and only draw; they do not mutate state and never reach outside the TUI.
- Data changes flow in as `UiCommand` and are validated and applied by `TuiApp`. Work that belongs to the application layer leaves the TUI as `UiEffect`; the TUI never performs it directly.
- Renderers must receive typed component props plus their component config and `UiTheme`; do not import, accept, or inspect `TuiApp` from `src/tui/components/`.
- Build immutable props at the composition boundary. A component may read only the contacts, relays, messages, focus, and local UI state that it needs for that frame.
- Make component changes through `UiConfig`, `UiTheme`, `LayoutSpec`, and the relevant component config. Do not introduce renderer-local colour, breakpoint, padding, or geometry constants when the setting belongs to a reusable preset.
- Keep input mapping independent of application ownership: `input.rs` consumes `InputContext` and returns `Action`; it must not mutate data or depend on `TuiApp`.
- Construct test and preview apps only through `TuiApp::demo()`. Keep fixtures in the test module that uses them; do not add fixtures or demo-only constructors to neutral view/data types.
- Test components with local typed props and `TestBackend`, without constructing `TuiApp`. Never disable or gate tests to bypass a props/config migration; migrate or replace them with equivalent direct-component coverage.

## Secrets and storage

- Store device secrets in the platform keychain. The one exception is the documented development profile (`RATHOLE_STORAGE_PROFILE=dev`), which uses an unencrypted, owner-only `0600` development identity file; its exact paths are in `docs/development.md`. Never copy, share, commit, or synchronize that file. All other stored content is public configuration.
- Never persist recovery phrases, private keys, or device secrets in plaintext files, logs, snapshots, or tests beyond that development file.
- Never expose key material in errors, logs, or debug output.
- Do not claim that a network, relay, identity, or encrypted payload operation happened unless the implementation actually performed it.

## Engineering workflow

- Use OpenSpec only for major features that substantially change product behavior,
  architecture or compatibility contracts. Follow the [OpenSpec workflow](docs/development.md#openspec-workflow)
  before implementing such features.
- Handle routine work directly, including documentation, releases, tests, tooling,
  local refactors and fixes that restore intended behavior. Keep affected specs
  and docs accurate without creating a proposal or archive for these edits.
  Review, security checks, compatibility approvals and Git authorization still apply.

- The project targets Rust 2024 with MSRV 1.91 (`Cargo.toml`).
- `just dev` is the normal local run command: it builds, signs, and runs with the development storage profile. See `docs/development.md` before running the app.
- Run these gates before handing off a change:

  ```sh
  cargo fmt --all -- --check
  cargo clippy --locked --all-targets --all-features -- -D warnings
  cargo test --locked --all-targets --all-features
  ```

  `.github/workflows/pr-check.yml` is authoritative for this list. When a gate changes, update the workflow, `docs/development.md`, and this block together.
- Prefer small, focused modules with explicit public interfaces.

## Commits

- Commit only when the user explicitly requests a commit. Never commit as a side effect of finishing a task, and ask before committing a plan or decision you are about to execute.
- Follow the Conventional Commits convention this history already uses: `feat:`, `fix:`, `refactor:`, `docs:`, `test:`, `chore:`. Be specific and name the behaviour: `feat: add bounded reconnect backoff per contact session`, not `update code`.
- Announce breaking changes explicitly: name them in the commit message and call them out when reporting the work.
- Never stage blindly: no `git add -A` / `git add .`. Stage explicit paths for exactly the files the commit is about, and read `git status` before committing. The user's working files must never enter commits, gitignored or not.
- When a gate and a commit are chained, the chain must be failure-aborting: `check && commit`, never `check; commit` — a red gate must make the commit unreachable, not optional.

## Rust code and documentation

- Document contracts, not mechanics. Module and item docs state purpose, inputs, outputs, ownership and lifecycle, error behavior, invariants, concurrency assumptions, security constraints, and externally visible side effects.
- A doc comment that restates the signature, and a comment that narrates the next line, are defects. Comments state invariants, constraints, and non-obvious *why*; most code needs no comment because the names carry the meaning.
- Keep documentation synchronized with behaviour whenever the code changes.
- Do not leave `//!` or `///` scaffolding around a function that no longer does what it says, and do not document an unbuilt future design as if it existed.

## Code style

- **Naming**: clear, descriptive names that read as plain English — `remaining_attempts` over `rem`, `parse_endpoint_id()` over `parse_ep()`. Abbreviations only when universally understood (`id`, `url`, `config`).
- **Functional style**: prefer iterator chains over manual loops with mutable accumulators when they make intent clearer. Do not force it when a loop reads better; hot paths often should be plain loops with no per-iteration allocation.
- **No incomplete code**: no TODO stubs or placeholder implementations. Every piece of code ships complete and functional. If a task is too large, discuss scope reduction rather than writing skeleton code.

## Security

Write code to high-assurance standards. Code involving cryptography, authentication, parsing untrusted input, crossing process/FFI boundaries, spawning processes, filesystem access, or concurrency requires extra care and scrutiny.

- Prefer secure-by-default designs over manual discipline at every call site: validating constructors, schema validation on arrival at every trust boundary, centralized path resolution and checking.
- Never build shell strings from data. Spawn processes with argument arrays, and resolve and check paths centrally instead of joining user-supplied components ad hoc.
- Executable content and data content are different things. If a format is supposed to be data, it must never gain an eval path, dynamic import, plugin hook, or shell interpolation for user-supplied code — that boundary is what makes untrusted content safe, and breaking it is never acceptable.
- Render untrusted text as text: message bodies, contact names, relay URLs, and peer-supplied error strings must never reach the terminal as control sequences.
- For cryptography: do not implement primitives or protocols — use established, audited libraries. Assume side channels exist: constant-time comparisons for anything secret-dependent, and never expose key material in errors, logs, or debug output.
- Adding a dependency means trusting its authors with arbitrary code execution — supply-chain risk is real. Only use well-known, actively-maintained packages; for anything less established, ask the user first.
- Think adversarially about your own designs and code. Review the diff for security issues relevant to the changed code (injection, path traversal, terminal escape injection, unvalidated input at boundaries, auth gaps, hardcoded secrets) and report findings before reporting the work complete.

## No Silent Failures

Crashes make bugs obvious and fixable. Silent fallbacks make bugs hard to find.
Fail loudly when something goes wrong — never hide bugs behind default values or
fallback behavior.

- If a condition indicates a programmer error, panic or assert. Do NOT silently fall back to a default: `unwrap_or(8080)` over a missing configured port hides missing configuration; assert it exists instead.
- Do not type values as optional when they are always expected to be present. Use direct access and let violations crash — that is a bug to fix, not a case to handle.
- Do not add defensive code for "impossible" cases. If a branch should be unreachable, fail with an error saying so — never a silent default. Use exhaustive `match` over closed sets so adding a variant breaks the build, not the runtime.
- Do not swallow errors that indicate bugs. If parsing internal data or indexing a structure you just built can fail, that is a bug — let it crash. Discarding a fallible result with `let _ =` or `.ok()` is forbidden where the failure matters.
- Every raised error includes what went wrong and the offending values: `unsupported contacts file version 3 in ~/.config/rathole/contacts.toml`, not `invalid input`. The one exception is secret material: name the field, never the value.
- Validation happens at IO boundaries (file load, network, IPC, user input) with strict schemas — reject bad data with specifics, never repair it. Past the boundary, data is trusted and invariants are asserted, not handled.
- Environmental failures (disk full, permission denied, unreachable relay) are hard errors surfaced to the user, naming the operation and the OS or transport error. Never continue in a silently degraded mode. Report the error you observed; do not speculate about causes you did not measure.
- Shell content — `just` recipes, CI `run:` steps, any script — fails fast: `set -euo pipefail`, or for `just` `set shell := ["bash", "-euo", "pipefail", "-c"]`.

## Types Guarantee Correct Use

**A type's signature must guarantee that it can only be used correctly.** Making
invalid states unrepresentable is the best-known instance, but the principle is
broader: design every API so the misuse you would otherwise document, review for,
or debug is instead a compile error or unwritable. If correct use depends on a
calling convention the signature doesn't force, redesign the signature.

- Constrained values get their own types with validating constructors — a normalized 0…1 parameter, a peer ID, a message ID, a byte budget. Construction is the only way in, and construction fails loudly on violation. Raw numbers and strings are for values with no invariant.
- A type that encodes an invariant is not an abstraction. Single-use newtypes and validating constructors are required; traits, generics, factories, and "for flexibility" parameters still need a second real use.
- Parse, don't validate: unvalidated input crosses the boundary exactly once, becoming rich domain types. Downstream functions accept only those types, so "forgot to validate" cannot be written.
- Put units in types (`Seconds`, `Ticks`, `Bytes`, `Cents`). A unit mixup must fail to typecheck. Names alone are NOT enough for domain quantities — use newtypes with unit conversions as the only constructors. Distinguish quantities that look alike but make different claims (integer grid positions vs. continuous positions).
- State that must change together lives behind one object whose methods preserve the invariant; no naked setters that can desynchronize sibling fields.
- An operation that can legitimately refuse returns a result the caller must explicitly handle — never a boolean the caller can ignore. Mark it `#[must_use]` where ignoring it would be a bug. (Bugs still crash.)
- Detect "did X happen" by reading a direct fact — a monotonic counter, an identity — never a proxy (stack depth, array length, a timestamp) that can alias under saturation or reuse.
- Resource lifetimes: when a lifetime is lexical, expose only a bracket construct (acquire, run, release in `Drop`) so leaking is unwritable. When a lifetime spans events, acquisition goes only through a shared lifecycle primitive whose signature demands everything abnormal-end handling needs; release on every exit path is that primitive's tested contract, not each call site's memory.
- Escape hatches that silence the type system (`unsafe`, unchecked casts, `unwrap()` on caller-influenced input) require a comment stating why they are safe. Prefer type guards and schema-validated parsing at boundaries. Use `unsafe` only where no safe design exists, never to silence the borrow checker.
- Cross-cutting policies (write gating, locking, validation, sanitization) are enforced at ONE structural chokepoint that all call sites flow through, with tooling making bypass a build failure — never by remembering to add a guard at each site. Per-site discipline produces endless hole-patching; a chokepoint makes the next hole impossible to write.

## Formats and Interfaces

**Anti-Postel: be strict in what you accept AND strict in what you emit.** The
robustness principle is how format ambiguity, parser divergence, and security bugs
are born. Accept exactly what the spec defines and reject everything else with
specifics; emit exactly one canonical encoding, never "whatever happens to parse."
Leniency in a parser is not kindness — it silently becomes part of the format,
because whatever you accept, someone will ship.

- Reject, don't repair: malformed input is an error naming what's wrong, never a best-effort fix-up. There is no "probably meant" branch.
- No undocumented acceptance: if the parser takes it, the spec says so. If the spec doesn't say so, the parser rejects it.
- Canonical output: one valid encoding per document. If the format promises canonicality, test that re-encoding is byte-identical.

**Compatibility is a promise you make explicitly, not a default you drift into.**
In this project the surfaces that carry a promise are:

- the v1 CBOR wire protocol in `src/protocol/` (`PROTOCOL_VERSION`);
- the versioned `contacts.toml` document and the peer-ID text form it stores;
- the documented `RATHOLE_*` environment variables and CLI flags.

Everything else is internal and freely changeable, including `relays.toml` — relay
configuration is declared an internal surface with no compatibility promise, so it is
rejected rather than migrated when its version does not match. Internal surfaces also
cover TUI configuration and presentation, in-memory session and view types, and internal
module APIs. For internal surfaces the delete-don't-deprecate rule below applies: change
them and update every consumer in the same commit, bumping the stored version when the
document shape changes. For surfaces that DO carry a promise:

- Breaking changes happen only behind an explicit version bump, and are always announced, never incidental: named in the commit message and called out when reporting the work.
- **Changes to promised surfaces stop for user sign-off.** Present the exact proposed change (signature, field, semantics) and wait for approval before it lands. No proceed-and-inform-later.
- Keep a fixture corpus: real artifacts from every supported version live in the repo, and each must load (and round-trip byte-identically where promised) as a permanent test. A fixture is never deleted or regenerated to make a test pass while its version is still supported.
- Round-trip property: `decode(encode(x)) ≡ x` over generated valid inputs, not just hand-picked examples.
- Every constant the format commits you to lives in one module under a snapshot test — changing one without a version bump in the same commit is a test failure, never a quiet edit.
- Specs ship test vectors: a clean-room re-implementer must be able to verify their implementation without reading your code.
- Determinism is tested, not assumed: same inputs ⇒ bit-identical outputs, proven by differential tests; no wall-clock reads or unseeded randomness in deterministic paths.
- Crash consistency: persistence writes are atomic (temp + rename, stated fsync policy); every reader has torn/truncated/garbage fixtures proving corruption becomes a boundary rejection — never a crash, never a silent repair.

## Editing Code — Never by Pattern

**Mass edits are never done with a regex, and the context of any edited code must be
understood before it is edited.** Edit site by site: read each one, know what it
means, change it deliberately. Pattern _searching_ to find candidate sites is fine —
the ban is on pattern-driven _writing_. A regex matches a shape; what matters is the
meaning, and identical text can mean different things in different domains. Only
reading the call site tells them apart.

Mechanical tooling is the exception: `cargo fmt`, `clippy --fix`, and an IDE or
rust-analyzer rename are the correct way to apply a mechanical change everywhere at
once. The ban is on regex- or `sed`-driven semantic rewrites of code.

## Maintainability — Anti-Entropy Rules

A codebase built fast rots in predictable ways. These rules stop each one.

**One way to do each thing.**

- Before writing any function, component, or pattern, search for an existing one that does the job. Extend or reuse it; never write a parallel implementation.
- Finding two near-duplicates makes unifying them part of the current task, not a someday-cleanup.
- One canonical name per domain concept, everywhere. Never introduce a synonym for an existing concept; a new concept gets a named type in the core layer first.
- Constants and magic values have one home. Repeating a literal is a bug waiting to desynchronize.
- The same goes for every shared surface, not just literals: option lists, validation bounds, schemas, vocabularies, and command lists. Define once; every consumer imports or composes it. A second dialog, boundary, validator, or document must never restate its own copy — even a copy that looks locally complete will silently drift.

**Delete, don't deprecate.**

- When a project has no external consumers of an interface, changing it means updating every call site in the same commit — no compatibility shims, re-export layers, or deprecation markers.
- Replaced code is removed in the commit that replaces it. No commented-out blocks, no unused exports, no `-old`/`-v2` files. Version control history is the archive.

**No premature abstraction.**

- Write the concrete version first. Extract an abstraction only when the second real use exists — not when you predict one. Interfaces with one implementation, factories, managers, and generic parameters "for flexibility" are slop.
- No configuration options, feature flags, or fallback paths nothing uses. Every branch must be reachable by a real requirement.

**Files and structure.**

- When a file grows past a few hundred lines, look for the module boundary trying to get out — but don't shatter code into fragments either; a file holds one coherent concern.
- Respect the project's dependency direction (UI depends on core, never the reverse; core stays free of platform concerns).
- Import from the defining module; avoid barrel/re-export layers that hide structure and breed cycles.
- No ad-hoc documentation litter: durable docs, plans, and specs live only in the locations listed under "Where durable state lives".

**Consistency beats local taste.**

- Before writing in any area, read the neighboring code and match its patterns. If a pattern deserves changing, change it everywhere in a dedicated refactor commit — never fork a second style alongside the first.

**Gardening is part of every milestone.**

- No dead code, no known duplicated logic, no lint suppressions without justification, sane file sizes, dependency rules passing. Entropy is removed on the spot, not logged for later.

## Working Style

- Push back on genuinely bad ideas, with reasoning. Point out bugs, misleading names, and better approaches when you see them. Direct but collaborative.
- If requirements are ambiguous or a design decision could reasonably go multiple ways, ask rather than guess. A quick question is cheaper than reworking a wrong assumption.
- **If a prompt looks damaged or wrong, STOP and say so** — truncated mid-sentence, duplicated blocks, garbled copy/paste, references to context that doesn't exist, or instructions that contradict prior decisions without acknowledging they do. Do not execute a best-guess reconstruction. A mangled prompt executed faithfully is worse than a delay.
- **Decisions live in the repo, not in chat.** Write a mid-session ruling or plan change into the document named under "Where durable state lives" before executing it. If the session ended the moment after the message was read, the repo alone must be enough to act on it.
