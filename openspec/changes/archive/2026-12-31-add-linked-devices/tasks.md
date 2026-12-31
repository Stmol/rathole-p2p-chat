# Tasks

## 1. Owner and secondary (lead)

- [x] 1.1 Extend the signed roster codec and device requests. Test one-device compatibility, all consents, bounds, ordering, malformed requests, replay and permanent withdrawal.
- [x] 1.2 Implement atomic linked markers and role-aware bootstrap. Test restarts, actual device checks, clean-profile enforcement, retained data without a marker and unavailable signing authority. Document storage and upgrade limits.
- [x] 1.3 Add devices request, approve, list, link and revoke, plus complete invite renewal and inspection. Exercise isolated CLI flows and rejection paths. Document commands, risk of forwarding evidence and manual distribution in README and CHANGELOG.

## 2. Permissions and targeting (contacts developer)

- [x] 2.1 Read v1 approvals and persist bounded v2 per-device decisions. Test partial removal, duplicate grants, replay, explicit updates, withdrawal and preservation of contacts.toml. Document effective permissions.
- [x] 2.2 Expose separate device rows under a common verified account. Verify selected delivery and local removal with TUI and session tests.
- [x] 2.3 Exercise three isolated running profiles, confirm linked identity after restart, target a secondary without fan-out and verify that importing the withdrawal blocks the removed device.

## 3. Integration (lead)

- [x] 3.1 Review the complete diff for authority leaks, input validation, persistence and compatibility. Run formatting, Clippy, full Rust tests and strict OpenSpec validation.

- [x] 3.2 Pin pending requests before output, block normal bootstrap and test retries, mismatches and TUI refusal. Explain declined requests and loss of withdrawal history.
- [x] 3.3 Show active, revoked and locally restored grants before saving. Keep the account label visible with unread counts.

## Workflow follow-up

- Sync all three capability deltas, archive after review and validate the resulting specs.
