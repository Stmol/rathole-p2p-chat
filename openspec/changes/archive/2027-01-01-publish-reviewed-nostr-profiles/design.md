# Design

## Context

SQLite v5 already binds each approved event to its exact signed bytes and reservations. The running session currently handles a roster only. The CLI has a separate single-relay NIP-05 path.

## Goals / Non-Goals

Keep one consumable owner review with separate event selections. Keep sockets, signing and SQLite writes outside rendering. Leave contact discovery, relay defaults, credentials and chat permissions unchanged.

## Decisions

- Show the union of configured search relays and selected name recipients before reading. Relying on one empty publication relay risks deleting an existing profile. Require complete empty responses from every source and at least two sources for initial creation. An unavailable source can coexist with a confirmed latest event.
- Verify full profiles and retain unknown JSON values and tags. Change display_name and only supply name when missing. Wait for a later second before signing. Keep the explicit CLI destination and existing rejection of missing or different nip05. Compare local history even on an empty relay and never substitute a minimal event for known data.
- Keep the private name separate from the public draft. Bind confirmation to the reviewed choices, owner, relevant signed state and destination policy. Abort the whole review on any preparation error. Commit selected approvals together to avoid authorising only part after a storage error.
- Reuse the existing reserve, recheck, exchange and receipt flow for both kinds. Key cancellation by event kind and relay so shared destinations stay independent. Persist the approved self profile for subsequent edits even after stop. Only roster status schedules renewal.
- Keep credentials inside blocking workers. Read public state for preflight, then recheck identity and signed history in the signing worker. Cancel superseded work before recording newer or conflicting observations even if SQLite reports an uncertain commit.
- If an initial send failed and all sources complete without newer or conflicting evidence, offer fresh review of the identical event for the same draft only while its approval is current. After withdrawal, a cache alone cannot establish that its contents remain safe to publish.
- An authenticated successor or equal-time competitor containing potential key material revokes the old name approval even though its body cannot be retained. Cancel pending sends before the durable withdrawal and report the unsafe content. A canonical short NIP-05 local name may share a secret prefix only in the top-level address field. Scan all other fields and tags independently.

## Risks / Trade-offs

- A relay may hide newer data. Disclose coverage and never claim global knowledge or indexing.
- The CLI can still create an initial NIP-05 record with one explicitly selected empty relay when no local history exists. Preserve its warning and command contract. No automatic extra recipients.
- Republishing a known complete profile to an empty relay could disclose extra fields or tags without review. Refuse that case and direct the owner to Profile. Only a matching minimal NIP-05 event is eligible for replay.
- Socket cancellation cannot retract sent bytes. Stop future work durably and discard obsolete receipts.

## Migration Plan

Use existing v5 tables. No default consent or data conversion. Before reverting to roster-only code, stop profile retries in the current client.
