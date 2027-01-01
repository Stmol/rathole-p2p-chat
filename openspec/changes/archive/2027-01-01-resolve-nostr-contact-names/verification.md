# Verification

## Local checks

- `cargo fmt --all -- --check` and `cargo clippy --locked --all-targets --all-features -- -D warnings` passed.
- `cargo test --locked --all-targets --all-features` passed 507 tests across seven targets. The sandbox denied loopback listeners on the initial focused run. Tests with local listeners ran outside that restriction.
- Strict OpenSpec validation passed for the change and all 14 active items at implementation review. The schema reported all four planning artifacts present.

## Runtime observations

Two terminal clients used disposable development profiles and local relays. Key lookup requested both event kinds and showed the public name before approval. After cancellation and restart, the searching client had no grant or cached friend profile. Explicit approval persisted contact 1 and grant 1. A rename followed by another rename under a private alias preserved those IDs across restart. Clearing the alias showed the latest public name. The other client had no reciprocal grants.

Application tests exercised address loss, explicit recheck and reassignment with local fixtures. A live conversion retained an in-flight message while replacing the independent grant. Coverage includes absence of a signed profile, interrupted and conflicting replies, evidence capacity and strict CLI lookup. The checks establish local behavior only. No external publication, public index test or two-machine acceptance run was performed for this change.

## Security review

Review found that rejecting an entire group of conflicting profiles could discard safe evidence. The client now retains safe competitors and rejects older or equal claims in the session after seeing an event that cannot be persisted safely. The timestamp barrier for such an event expires at restart. Signed bodies containing secret prefixes stay out of new cache and evidence writes. Public labels with controls, misleading directional formatting, hidden hexadecimal keys or no visible cells cannot replace a cached name. The direct dependency on unicode-width reuses the already locked library.
