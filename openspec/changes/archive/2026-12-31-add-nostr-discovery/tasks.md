# Tasks

## 1. Relay and evidence (lead)

- [x] 1.1 Add bounded WSS and literal loopback WS transport. Exercise endpoint validation, matching REQ/EOSE, EVENT/OK, rejection, disconnects, deadlines and limits with a local WebSocket server. Document the adapter contract.
- [x] 1.2 Verify roster and metadata events with rust-nostr. Test signed scope, duplicate IDs, revision conflicts, expiry, order, malformed replies, wrong author and preservation of existing profiles.

## 2. Domain verification (HTTPS developer)

- [x] 2.1 Implement typed NIP-05 identifiers and pinned public-only HTTPS resolution. Test syntax, special addresses, mixed DNS answers, strict exact-name mapping and response bounds. Document the adapter's security constraints.
- [x] 2.2 Verify a real local TLS exchange with a controlled resolver and trusted test CA, including refusal of invalid certificates, redirects and unexpected keys. Provide a test-only fixture usable by application tests without production overrides.

## 3. Commands and user guidance (lead)

- [x] 3.1 Expose offline key hex and explicit publication. Verify primary-only access, privacy warnings, matching name checks, metadata preservation, acknowledgement and partial failure. Document hosting, profile replacement risk, republication and public disclosure in README and CHANGELOG.
- [x] 3.2 Implement read-only lookup and explicit add through existing invitation verification and approval. Exercise both identifiers against local infrastructure, including key mismatch, missing evidence, replay, withdrawal and unchanged permissions on failure. Document network and storage boundaries.

## 4. Integration

- [x] 4.1 Review the complete diff for unintended publication, trust boundaries and compatibility. Run formatting, Clippy, full Rust tests and strict OpenSpec validation. Keep all test publication local.
- [x] 4.2 Compare the confirmed key before contacting the relay. Test direct and HTTPS-derived mismatches without a connection.
- [x] 4.3 Make publication, inspection and approval reporting fallible. Test closed output and exact partial acknowledgements.
- [x] 4.4 Bound discovery shutdown after timeouts and test with blocked background work. Document the resolver limitation.

## Workflow follow-up

- Sync both capability deltas, archive after review and validate the resulting specs.
