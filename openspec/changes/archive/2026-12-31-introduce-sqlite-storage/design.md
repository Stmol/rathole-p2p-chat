# Design

## Context

The public storage module already exposes typed device contacts. Account bootstrap combines public markers with secrets, while the friend repository validates signed approvals against device contacts. A device-only contact currently stores just its peer ID. The database must preserve the evidence behind decisions that a flat contact list cannot express.

## Goals / Non-Goals

- Provide a concrete library API exercised directly against disposable files. Keep SQLite and filesystem concerns inside storage.
- Exclude profile path selection, legacy import, credential binding, role transitions, dual writes and transport integration. No aliases, contact upgrades, relay tables, history or search.

## Decisions

### Separate creation from reopening

Use bundled rusqlite 0.44.0 to keep SQLite features consistent across builds. Expose a narrow production-compiled repository under storage with explicit creation, verified reads and typed mutations. Exercise it through tests without test-only compilation of the implementation, lint exemptions or a runtime feature switch. Keep raw SQL and connection handles private.

Use a protected directory and exclusive file creation with owner-only Unix permissions. Reject unsafe paths and URI or in-memory redirects. Open existing regular files without create permission. Install strict tables, initial public state and schema version in one transaction. Check the actual schema, integrity and foreign keys on reopen. A version number alone cannot detect missing constraints. Reject incomplete initialization even if a failed attempt left a file behind.

### Keep signed facts separate from decisions

Reserve SQLite journal, WAL and shared-memory suffixes case-insensitively on both open and create. A store must never double as another store's recovery file. Process tests run in a disposable working directory with an explicit child invocation and a handshake over standard input. They never accept an inherited database path.

Persist one local public record binding the account and endpoint to an owner, pending or linked role. Validate the optional owner roster against its primary, a pending request against the consenting peer and owner, and linked evidence against the secondary. Reuse existing verification including canonical byte comparisons, with no transport newline accepted in storage. Never pass a credential-bearing identity to this API.

Keep one canonical signed event per approved account, including accounts with zero grants. Read revision, membership and withdrawals from verified events rather than duplicating signed facts. A single active endpoint key space can represent both device-only entries and grants referencing an approved account by foreign key. Derive local removals from signed membership minus grants. Compare authenticated endpoint values, reject noncanonical database spellings and keep legacy parser compatibility unchanged.

Reuse invitation verification, successor checks and applicable friend limits. Bound input before materializing untrusted documents. Validate the full combined state in one consistent read. Separate explicit fresh approval from reopening historical evidence. Compare edits against committed history inside the write transaction so a stale replacement cannot discard removals. Never expose a blind full-state overwrite.

### Commit related decisions together

Require the reviewed snapshot for approvals and removals. Inside the immediate transaction compare the target account's entire previous decision, including absence, or the endpoint's previous owner and signed decision. Reject stale actions before any write, even when the proposed event has a newer revision.

Use parameterized statements and short [immediate transactions](https://www.sqlite.org/lang_transaction.html) with no busy wait. Enable and verify foreign keys outside transactions on each connection. Use a rollback journal in DELETE mode with [EXTRA synchronization](https://www.sqlite.org/pragma.html#pragma_synchronous) for directory durability on journal deletion. Check the effective policy and sync initial directory changes where applicable. WAL adds sidecars without a concurrency requirement here.

Explicitly commit only after validation. Report failed writes, rollback failures and uncertain completion without returning proposed permissions. Discard a connection with uncertain state and require a verified reopen. Never retry a mutation automatically. Keep network, keychain and UI work outside the transaction.

## Risks / Trade-offs

- Public relationships are sensitive → restrict files and report errors without dumping signed documents.
- A valid older copy can pass consistency checks → do not claim rollback protection against whole-file replacement or independent credential verification.
- Bundled native code adds build requirements → verify the locked build on available targets and record platform gaps.
- Crash simulations cannot prove physical power-loss behavior → distinguish tested interruptions from the selected durability policy.

## Migration Plan

There is no deployment step or data rollback for existing users. Only disposable stores exercise this schema. Change 03 must establish migration recovery, identity continuity against actual credentials and profile cutover before any runtime consumer switches.
