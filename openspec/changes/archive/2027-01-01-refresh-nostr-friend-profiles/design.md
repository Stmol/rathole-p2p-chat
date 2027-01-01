# Design

## Context

Stage 13 supplies authenticated friend labels, address badge reconciliation and combined roster lookup. SQLite v5 already stores an approved relay set and one check per active account contact. The existing `Repository::remember` replaces **all** discovery evidence for an account. Friend and owner reviews can depend on the complete snapshot. A profile-only write to that snapshot during review could lose withdrawal evidence or invalidate an unrelated approval.

## Goals / Non-Goals

Keep one writer in the application and one bounded profile-only read in flight. Separate permission to issue a query from authority to update the cache. Exclude new default operators, address traffic, publishing, device review, external schedulers and any changes to the chat allowlist.

## Decisions

1. **Keep the consent paths separate.** Friend details offers a one-time check with a fresh preview of the pinned account and current search destinations. Profile offers local background settings for primary and linked users. Display the exact selected search-enabled URLs, disclosure of all current and future active friends' public keys to each operator, first check, cadence and retry policy. A new consent starts unchecked. Confirm only a current reviewed selection. Persist it through `set_refresh_relays`. Deriving it from search settings would silently authorise new operators. Stop clears the set and schedules and cancels work. Remove disabled or missing URLs durably on startup and before saving a restrictive edit through the existing Nostr settings path. Preserve independent publication decisions and disclose any committed withdrawal if file replacement fails. Suspend on unverifiable state.

2. **Use the session event loop.** Keep a single cancellable network future and a Tokio wake time derived from the earliest eligible Unix timestamp. Recompute on startup, changes to eligibility, completion and release of a review. Recheck time before dispatch, including after sleep. Do not poll on every frame or spawn a task per friend. An active friend with no check is eligible immediately under explicit consent. Process due friends serially with stable ordering. Success and complete emptiness defer another check by 24 hours from completion. After the first failure retry once after one hour. If the preceding result was already failure, wait 24 hours after another failure. This uses the existing result and next time without a new counter. Do not replay missed intervals. A one-time check needs no background permission and creates no permission or retry job. With consent, a confirmed manual profile can satisfy the next daily check. Otherwise display the manual outcome separately.

3. **Protect foreground work.** Gate scheduling on previews, manual operations and open approvals, including owner publication and sharing. Pre-empt the automatic read before manual work and defer further dispatch and writes until foreground work finishes. Dropping the future releases sockets. Reject detached late results using request identity, contact and account pins, current grant instances, consent and verified policy. Explicit cancellation, removal and policy replacement invalidate even a later identical selection. No network await holds a transaction. Recheck eligibility and merge against current verified state at the single writer before committing. An unrelated publication receipt must not be overwritten. Cancellation must not look like a network failure or trigger a tight retry loop.

4. **Reuse profile selection and commit atomically.** Use `collect_profiles` and `select_profiles` with the full account history, including retained roster barriers, relevant binding proof and cached profile. Check capacity for the entire requested set before any network access. Reuse stage 13 metadata safety and unique latest signed event rules under [NIP-01](https://github.com/nostr-protocol/nips/blob/master/01.md). Detect complete empty subscriptions from actual source statuses even when retained history exists. Empty plus outage without a winner is failure. Keep safe signed conflicts and incomplete evidence even on failure. Never persist an unsafe body. Share the existing account history writer within a single verified edit for evidence, any confirmed cache entry and the applicable check. Separate commits could report fresh data with an obsolete schedule after a crash. Reconcile write errors before updating the view. Pause and report storage failure if a due result cannot be recorded.

5. **Project verified state.** Use typed effects and updates through the existing TUI boundary. Distinguish stale cached data, last check outcome and the next eligible time from the signed event's timestamp. A newer valid nameless profile replaces the prior profile. Preserve alias priority and the live conversation. Reuse stage 13 badge invalidation. Only explicit [NIP-05 verification](https://github.com/nostr-protocol/nips/blob/master/05.md) can establish or restore a badge. No profile refresh can change a binding or grants.

## Risks / Trade-offs

- Operators can correlate repeated reads → require an explicit destination review before enabling, keep Stop available and never promise to retract previous disclosures.
- Serial checks take longer during outages → keep the existing shared deadline per account and give user actions priority. A deferred check can run late.
- Clock or persistence errors could cause repeated queries → validate times, honour stored eligibility on restart and surface failures without spinning. A crash before committing a result can leave a check due.

## Migration Plan

Apply only after stage 13. Reuse SQLite v5 and TOML v2 as stored. Fresh and upgraded profiles have no automatic permission. Stop daily checks before rolling back to a build without refresh controls. Such a build can read v5 but cannot manage existing consent.
