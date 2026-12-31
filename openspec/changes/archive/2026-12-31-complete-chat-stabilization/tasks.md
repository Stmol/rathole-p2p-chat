# Tasks

## 1. Session lifecycle

- [x] 1.1 Reconcile closed primary before dispatch and timed release, isolate retries and reset stall observation on route changes. Test closure, selection and delivery identity without relying on recycled IDs.
- [x] 1.2 Separate automatic dialing from explicit reconnect and test inbound-first attachment.
- [x] 1.3 Preserve observed relay transitions and outage history for stall reports. Exercise coalesced updates and document the counters.

## 2. Chat and relay controls

- [x] 2.1 Preserve distinct drafts through pending admission and refusal. Test edits, navigation and retry and document the behavior.
- [x] 2.2 Refresh stale relay controls, reject non-public relay input and remove raw URL logging on edits. Test state changes and sensitive input.
- [x] 2.3 Verify receipt semantics, rebuild and cleanup against the application tests and update user documentation.

## 3. Development launch and integration

- [x] 3.1 Ensure the signed launcher uses the current host artifact even with Cargo target overrides. Verify the signature and actual client launch.
- [x] 3.2 Verify direct-only discovery, disclosed addresses and macOS failure guidance against the implementation and paired clients.
- [x] 3.3 Review the combined diff, run repository checks and record verification in PLAN.md.

## Workflow follow-up

- Sync all related capability deltas, archive completed changes and verify the resulting specifications before committing.
