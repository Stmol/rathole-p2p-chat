# Design

## Context

Change 05 maps conversations by ContactId and routes by GrantId. Change 06 separates detached Search from Completion::apply and Review::bind. Binding requires an existing approved account. The offline ConversionReview borrows ContactBook exclusively. Change 07's Profile work shares the running writer and adds asynchronous reviews. Integrate against its final interfaces before applying 08.

## Goals / Non-Goals

Keep one writer and one source of truth for live authorisation while network requests and human review remain interruptible. Preserve CLI checks, account roles, publication consent and single-destination delivery. Exclude remote friend requests, presence, history sync, automatic roster adoption and settings management.

## Decisions

1. **Separate search from decision.** Use typed UiEffect intents and UiCommand results, with TuiApp applying public data and components/state.rs holding temporary input, focus and scroll. Mask identifier entry until parsing succeeds to avoid echoing pasted or typed secrets. Reuse the public profile and identifier parsers. Preview configured destinations and optional hints offline. Run the existing bounded search outside the writer. Cancel on replacement, dismissal or shutdown and correlate every reply with the current request and target. Policy edits invalidate prior destinations. A detached task cannot write SQLite or change the clipboard.
2. **Keep authority in the application.** Store the verified review and an opaque single-use identifier in the session. A supplied public identifier pins its parsed account before lookup. For a new name, require a distinct affirmative full-key comparison through an independent channel before Add or Link. Never infer comparison from HTTPS or preselect it. Refresh devices by pinned npub even without a binding. Use preview_refresh separately for bound address checks because its outcomes update verification without providing a device review. Retain the binding across outages and treat verification as transient. Only a verified changed mapping clears it and triggers the warning.
3. **Commit one reviewed decision.** Extend the existing lookup review and SQLite approval and conversion operations. Project exact permission differences and stable device labels from the same verified event. Hold an owned conversion decision instead of borrowing the writer across frames. Bind Link to the matched contact and grant instance. Consume the decision once under the held profile lock, rechecking request, policy, snapshot, signed evidence including consents and withdrawals, expected author, ownership and current import window at commit. A stale decision requires new review. Persist a reviewed address with the approved contact in the same transaction so a second failed bind cannot leave partial success. Retain authenticated discovery barriers independently of approval or cancellation. Use the same writer for rename and removal.
4. **Install verified outcomes.** Reuse ContactBook::write and session contact reconciliation for every mutation. Distinguish unchanged, verified committed with warning and stop. Never run CLI commands or reacquire the profile lock. Update the allowlist and retire obsolete grants before further admissions, surfacing cleanup errors. Reconcile TUI rows by ContactId and routing by continuous GrantId. Rebuilding the app would discard drafts and misroute delayed events. Reuse the Profile clipboard boundary for the selected friend's key and validate the target immediately before copying.

## Risks / Trade-offs

- Re-entering a bound address through Add friend is an address recheck. Pin the original account before dispatch and preserve the original contact ID and address in a reassignment warning, even after reconciling a write error or switching conversations.
- A concurrent Profile edit can invalidate a snapshot during review → explain the stale decision and require review again. Never silently substitute a newer roster.
- A relay can omit newer information → show partial coverage and known pending withdrawals without claiming global freshness or immediate remote logout.
- Narrow screens can hide essential permissions → allow scrolling or block confirmation behind the resize prompt.
- A late result could revive a removed contact → invalidate the request on contact mutation and compare the original grant instances before applying results.

## Migration Plan

Use existing verified profiles after 05–07. Conversion is opt-in per contact. No bulk conversion, migration or permission rollback is required. Reverting the UI must preserve committed decisions and retained withdrawals on a schema-compatible build.
