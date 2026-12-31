# Design

## Context

The current network exchange buffers events until EOSE and loses them on error. The application resolves names before checking an independently supplied key and calls a single relay. The owner signs under the profile lock. SQLite v2 verifies stable contact and grant identities and settings v1 describes only Iroh. See the [product plan](../../../docs/nostr-contacts-and-configuration.md), especially §§6 and 8.

## Goals / Non-Goals

Provide application operations usable under the existing profile lock and return public typed results. Keep signing, validation and storage outside renderers. No background directory crawl, NIP-65, TUI screens, clipboard access, new CLI inputs, automatic contact updates or chat retransmission. Changes 07, 08 and 09 own profile, review and settings interactions respectively.

## Decisions

### Policy and profiles

Use one parsed Nostr relay value across settings, hints and transport, with narrower constructors for saved and shareable destinations. Keep the existing CLI parser's routing paths, queries and loopback rules. Saved rows require root URLs without query, fragment or userinfo, including empty components. Check raw authority before normalization. Bound configured and selected sets to eight each, reject duplicates after normalization and never truncate silently. An empty set is intentional. Preserve all rows through Iroh edits and rollback. Search and publication eligibility are independent. Changing either cannot grant sharing consent.

Evaluate three or four read candidates against the strict client. Record separate evidence for read compatibility, latency, actual roster retrieval and write acknowledgement. Historical measurements in §6 establish only individual attempts. Do not send profile data or perform public writes. Ship only evidenced choices, document limited coverage and leave unverified candidates out of defaults. No runtime probing on startup or merging new defaults into saved policy.

Use the pinned nostr 0.45.12 Nip19Profile codec for [NIP-19](https://github.com/nostr-protocol/nips/blob/master/19.md). Its decoder skips some malformed fields. Enforce a bounded application subset before trusting data, including one key, up to eight ASCII relay fields and no lossy conversion, duplicate keys or ignored extra payload. Limit encoded input to 4096 bytes. Reject secrets before formatting any errors. An unusable hint confers no authority. Expose a one-search approval for additional safe destinations without changing preferences. Never resolve unapproved hints merely to display them.

Only public WSS root destinations qualify for hints. Reject private names, credentials, paths, queries and non-public or mixed DNS answers. Reuse NIP-05 address checks. Connect to checked IPs with original hostname TLS and no redirects, preventing DNS rebinding between validation and use. Explicitly configured private relays stay local to that policy. Generate a preview from approved shareable values only. Compare the decoded export to the immutable preview and invalidate on selection changes. Bare npub requires no network.

### Concurrent evidence

Use bounded concurrent futures with one ten-second absolute deadline including [NIP-05](https://github.com/nostr-protocol/nips/blob/master/05.md) HTTPS, resolution and all subscriptions. Check the expected key before relay requests. After resolution run one roster query per permitted destination and, for names, a separate kind 0 query per destination. Preserve existing message, byte, roster and shutdown bounds. Use the existing [NIP-01](https://github.com/nostr-protocol/nips/blob/master/01.md) frame validation. Never display arbitrary relay text. Keep per-source observations outside the timed read future so a deadline, disconnect, malformed tail or wrong subscription cannot erase earlier evidence. Cancel sockets on obsolete requests and exclude stale completions from review.

Verify ID, signature, author, kind and address before comparison. Use authenticated created_at even when signed roster content fails validation. Distinguish invalid signatures or unrelated scopes (source error only) from an authentic event targeting the Rathole address with invalid body, extra tags, invalid device consent or inconsistent revision (blocks fallback). Deduplicate by event ID while retaining which sources reached matching EOSE. Compare sorted revisions with the existing successor checks and accepted local history. Detect same-revision conflicts before picking a winner. Preserve withdrawals through missing intermediate revisions. A disputed or malformed latest observation needs a strictly newer valid successor consistent with known withdrawals. Never use relay order or majority to break a tie. For profiles check only the greatest authenticated timestamp for conflicts and exact name. Require complete evidence independently for each winning ID. An incomplete duplicate cannot negate an identical complete winner.

Persist bounded signed evidence of outstanding barriers for profile-backed searches, including competing IDs and withdrawal evidence, separate from permissions. Reverify it on load, including the distinction between an authentic envelope and an invalid body. Do not retain arbitrary search logs. Fail closed on evidence storage limits or failure. Check local history, current request, timing and selection again before consuming a review. CLI lookup remains stateless. CLI add still checks the independently supplied npub before relay access and committed history before approval.

Limit evidence to 2,048 events per profile. Before DNS or dispatch the sole current request must have room for 64 messages per selected subscription including approved hints and kind 0. This allows two maximum searches of eight destinations and two subscriptions without increasing the 64 KiB event bound. The maximum serialized event payload is 128 MiB, excluding decoded objects and database overhead. Keep a single latest signed state per kind when it subsumes earlier evidence. Do not lose knowledge of a signed withdrawal or allow a later replay because a conflicting response would exceed capacity. Check the same roster history for explicit approval and conversion, and signed profile history for named approval. Compare event IDs independently of signature encoding.

Bind a verified name only to the reviewed contact and pinned account. A timeout returns unavailable, keeps the association and suppresses a verified badge. Restore verification only after HTTPS and latest signed profile agree. Valid HTTPS reassignment alone removes the old association transactionally and returns a notification without querying the new account. Reject stale refreshes after removal, reassignment or replacement. Never derive grants from a binding.

### Publication

Use a distinct owner operation to renew and review a public roster. Bind approval to the exact signed bytes, account, relay set and retry choice. A changed event requires fresh approval even after membership edits. A private issuance may invalidate an older pending job but never creates one. Provide renewal status during the last 24 hours of the seven-day window and report expiry separately. Explicit CLI publish retains its existing one-shot and optional name sequence, with no durable retry or storage of routing URLs that could carry secrets.

Persist the application publication and targets before dispatch. Reserve each attempt in a short transaction with an increasing identity before network I/O. Serialize dispatch eligibility with profile mutations. Check actual primary authority, consent generation, selected destination, current signed event, time and budget immediately before each send, also after restart. Never hold a SQLite transaction across network work. Cancel obsolete in-flight work and ignore late responses using publication, attempt, relay and event identity. Revocation cannot retract bytes already sent. Invalidate affected consent before committing policy removals so crash recovery cannot resurrect it. A failed edit may require fresh consent and must report that fact.

Retry only unconfirmed transient failures with explicit retry consent, at most twice after the initial attempt, after 5 and 30 seconds. Persist due times and consumed attempts. Treat refusals and invalid replies as visible terminal failures. Record a positive matching OK durably before counting it. A lost commit requires verified reopen. Resume pending work only through the authorised application service, never through read-only commands. No signing key is stored with jobs. Keep network errors separate from chat startup and live Iroh sessions.

## Risks / Trade-offs

- A relay can omit events even after EOSE → report consulted sources and avoid claims of global freshness.
- Signed conflicts can prevent discovery → preserve evidence and require a valid successor. Keep existing grants unchanged.
- Querying more operators discloses more keys → preview exact participants and forbid silent expansion.
- Defaults can become stale → document evidence and support user replacement independently of transport.

## Migration Plan

Read strict v1 settings without writing during inspection. At mutating startup convert via existing atomic replacement and verify v2, preserving the adoption marker, legacy paths and saved overrides policy. Upgrade verified SQLite v2 to v3 under existing locks after adoption and any v1 conversion. Start with no consent, attempts or bindings. Verify fresh, imported and upgraded stores through the same repository. Reopen after uncertain commits and verify all prior decisions. Settings and SQLite can advance independently. Never infer consent from configuration after interruption. Older binaries cannot use upgraded stores. Recover by rolling forward with verified state, never by dropping records or restoring stale grants.
