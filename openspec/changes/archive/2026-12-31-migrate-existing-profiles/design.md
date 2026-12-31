# Design

## Context

Change 02 is still in progress at proposal time. Its SQLite repository validates public rows, separates grants from signed events and rejects non-private database directories. Change 03 depends on its verified contract. Current account inspection takes only `identity.lock`. The TUI and offline writers hold `profile.lock`, then bootstrap or change roles under the identity lock. The TUI also retains the profile lock for settings. Existing CLI tests directly inspect several files that will cease to be authoritative.

## Goals / Non-Goals

Preserve existing account and endpoint semantics on both profiles through a verifiable one-way cutover. Keep migration local. No contact merging, new alias model, key rotation, new flags, new profile selector, relay migration, remote publication or chat history.

## Decisions

### Serialize through one coordinator

Pass existing lock guards into storage operations. A writer retains the profile guard, then takes the identity guard for bootstrap, adoption or role changes. Keep both until verification and cutover finish. Release the identity guard before returning to ordinary session work. Retain the existing exclusive profile lifetime for mutations and chat.

Allow `account` to inspect a completed profile under the identity lock without waiting for a long-running TUI. If adoption is required, drop that guard before attempting the profile lock, then acquire identity second and classify again. Coordinate concurrent first-use inspections with bounded retries and rechecks so both return the same npub. Report unresolved contention. Never wait for the profile while holding identity. Read-only commands that never used credentials bypass the coordinator.

### Classify before granting or creating authority

- Inspect the selected data root, known migration artifacts and existing credentials. Distinguish missing files from inaccessible files. Reject links, unshared-file violations and unsafe paths before writing or backing up. On Unix support an owner-controlled legacy 0755 Rathole directory by restricting that directory to 0700 before staging. Never change unrelated ancestors, shared writable directories or arbitrary link targets. Use 0600 for new files and protect backups on each supported platform.
- With no adoption evidence, retain supported fresh, pre-account device and interrupted bootstrap paths. Validate legacy inputs before making durable changes. Reuse an existing device and any saved owner credential. Never create replacements for pinned profiles, signed history without a pin or damaged established state. Record initialization progress so retry can distinguish creation interrupted between credential operations from missing previously established credentials.
- Match owner credentials to the pin and optional signed primary roster. Verify pending consent against the exact owner and actual device on a clean profile. Permit only the existing retry and linking paths while pending. Verify linked authorisation against the actual secondary without loading a local signer. Preserve unused original credentials. Reject conflicting owner history.
- Use the existing contacts v1 decoder and stored endpoint parser, including supported alternate spellings. Compare authenticated endpoints before converting to the canonical database form. Reject collisions. The current contact type has no alias field. Preserve public source documents and all represented metadata without inventing account associations.
- Reuse the friends v1 boolean and v2 ordered subset decoders, including record, byte and active-device limits. Import existing decisions as verified history, never through fresh invitation acceptance. Recheck signatures, consent, withdrawals and local exclusions. Keep zero-grant accounts.

### Make authority explicit across files

Use strict versioned progress metadata outside SQLite so loss of the database remains detectable. Keep it separate from config.initialized. Use atomic, synced public writes and directory sync on Unix. Track the expected public source set and recognized staging location. Avoid free-form paths in recovery metadata. No file existence heuristic or automatic downgrade.

1. Under both locks, preserve a private backup of only the validated public documents present among account.npub, roster.json, friends.json and contacts.toml. Never copy a directory, a secret, a lock or diagnostics. Record and verify the source set and bytes, including absence. Check that recovery still matches the source before continuing.
2. Build a separate database on the same filesystem through a creation-only verified import. Close it and reopen through the normal verifier. Compare account, endpoint, role, canonical proofs, revisions, withdrawals, removals and every effective grant with the source. Recheck credentials. Prepare a durable verified phase before installation.
3. Install the closed candidate without replacing any unrelated database. Sync, reopen and verify at the final path. A restart during installation must reconcile the final file with verified progress before proceeding. No runtime edits may use a candidate.
4. Atomically replace the former account marker with a versioned adoption marker that older clients reject. This is the authority switch. The marker identifies the store format and carries no account or permissions. Sync it before allowing new writes. Retire active legacy documents only after verified adoption, retaining protected originals. Document the downgrade boundary. Make interrupted retirement repeatable without touching unrelated files or rechecking an obsolete snapshot against later edits.
5. On restart resume only recognized phases. Reject foreign candidates, unexpected sidecars, damaged progress or divergent inputs. Never open version zero as an empty database. After adoption a missing or invalid store is a hard recovery error even when legacy files survive. Never replay backup data automatically.

### Route all current operations through the same verified store

Extend the repository only for actual consumers. Keep existing request retries, clean-profile checks, linked successor checks, owner renewal and revision rules, explicit approvals, restoration notices and freshness checks. Re-read state inside short transactions to exclude stale writes. Keep credential access, network operations and output outside transactions. Report post-commit output failures accurately. Relay acknowledgement stays independent of local roster issuance.

Replace file-backed application reads and writes for invitations, devices, discovery and chat. Preserve the TUI and network boundaries. After an uncertain commit discard the affected connection and reopen under lock before publishing decisions or retrying. Reconcile the live allowlist to committed state. If reconciliation fails, stop affected access and surface the error. Never undo durable withdrawal on cleanup failure.

## Risks / Trade-offs

- Multiple resources cannot commit atomically → test interruptions before and after each durable boundary, including failed sync and credential persistence.
- Whole-profile deletion or rollback can erase every local witness → document the limits of local recovery and require a verified current backup for manual restoration.
- A legacy client cannot interpret SQLite → test downgrade refusal and document that mixed-version access is unsupported.
- Public backups expose relationships → restrict access, avoid payloads in diagnostics and keep backups offline.

## Migration Plan

Ship only after Change 02 verification and isolated upgrades from real legacy formats. Test an untouched fresh installation and repeated upgrades through the normal binary. Before cutover recover from verified original sources only. After cutover restore only a verified current consistent database and matching adoption state while stopped. Never roll back permissions by relaunching the prior binary.
