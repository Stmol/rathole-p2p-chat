# Tasks

## 1. Network — grant-bound transport

- [x] 1.1 Change the allowlist, start, edit, state and dial APIs to carry the exact verified peer and Grant pair. Test replacement for unchanged peer, changed owner and same-owner regrant, preserving continuous sessions and bounded recovery.
- [x] 1.2 Bind handshakes, actors, streams and queue entries to their original grants. Test a delayed attachment, admission, saturated inbound publication and queued dispatch racing revocation. Verify cleanup failure cannot restore access.
- [x] 1.3 Carry the binding through IncomingText, PeerConnectionEvent and DeliveryHandle. Update src/network/chat/README.md and migrate transport tests. Verify publication before Accepted, matching rejection, wrong receipt, same-grant recovery before first stream and no second exchange after a lost receipt.

## 2. Application — committed contacts and submission policy

- [x] 2.1 Replace flattened chat startup, edits and rebind inputs with the verified contact and grant projection. Test primary removal, unchanged grants, duplicate labels, rollback and isolation on unverifiable writes. Verify device controls reject stale targets.
- [x] 2.2 Resolve one connected grant before admission. Test last matching Accepted, signed primary, canonical secondary ties, device-only routing, no connection and a chosen grant refusing admission with another available. Assert at most one attempt and separate draft refusal.
- [x] 2.3 Serialize bound receipt completion and routing updates. Test UnknownContact order across reconnect and rebind, disconnected oldest rejection, successful recovery, other rejection codes, inbound text and mismatched receipts. Verify fresh grants inherit no history.
- [x] 2.4 Drain accepted inbound records and preserve original settlement while discarding retired status. Hold all three events under A, release after A → B and separately A → B → A. Assert exactly one text, original row settlement only and unchanged B transcript, unread, diagnostics, routing and outcomes. Repeat status filtering across transport replacement.
- [x] 2.5 Exercise three isolated profiles over local Iroh with verified primary and secondary. Observe primary rejection without forwarding, manual secondary success, secondary disconnect and manual primary success after approval. In a separate run with neither approving, wait for both connections before each send and verify primary, secondary, primary, secondary. Count actual exchanges and accepted texts. Record verification in PLAN.md and update docs/architecture.md.

## 3. TUI — one conversation per contact

- [x] 3.1 Migrate ContactView, UiEffect, UiCommand, TuiApp and component state to stable contact keys. Test a shared transcript, unread count, selection, cursor, scroll, draft, pending text and Ctrl+R retry across navigation, reordering and replacement with a verified projection.
- [x] 3.2 Render grouped rows, scoped device diagnostics and controls. Verify mixed connection states, narrow layouts, terminal-safe labels, device removal preserving siblings and separate confirmed contact removal revoking all grants during reconnect. Migrate demo, preview and existing scenario coverage using TuiApp::demo() and direct component TestBackend tests.
- [x] 3.3 Show “This device has not approved you” for matching UnknownContact and explain approval when all connected devices rejected. Verify manual send remains available and distinguish refusal, other rejection, Delivered and Unconfirmed. Update README.md and CHANGELOG.md under Unreleased for the visible changes.

## 4. Integration and review

- [x] 4.1 Across transport, application and UI, verify lost receipt, disconnect and withdrawal with another connected device cause no replay. Review the diff for stale authority, logging, terminal safety, bounded work and unchanged v1, CLI, environment and storage contracts.
- [x] 4.2 Run cargo fmt --all -- --check, cargo clippy --locked --all-targets --all-features -- -D warnings and cargo test --locked --all-targets --all-features. Verify OpenSpec task evidence, artifact status and openspec validate --all --strict --no-interactive.

## Verification

- After the handshake fixture correction, review found no outstanding issues. Formatting, Clippy with warnings denied, all 375 tests, locked offline checking on Rust 1.91 for all targets and features, strict OpenSpec validation (14/14 before archive) and git diff --check passed.

- Signed clients built with `just build-client` ran in separate PTYs and disposable development homes on one Mac in direct-only mode without public relays. A two-client run delivered four of four messages across restart.
- The three-client run linked Bob's devices through request, approval and linking. Alice saw the primary's UnknownContact and explicitly sent the next message to the linked device. With that device offline and Alice approved on the primary, two further manual sends succeeded on the primary. With neither device approving, four manual attempts alternated primary, linked, primary, linked. No text was accepted in that run. Receipt IDs matched and no automatic sends appeared.
- The loopback lost-receipt test closed the connection after reading the first text. The next stream after recovery carried only the new manual message ID. The test recorded two exchanges in total. Separate tests covered queued cancellation on removal, stale grants, mismatched receipts, routing with connected siblings and delayed UI settlement. Review of the completion path confirmed it has no send operation.
- A targeted rerun observed a handshake abort before the first send with the short retry fixture. The test now uses the shared handshake fixture. The five-second scenario deadline and exchange assertions are unchanged. All ten targeted tests passed together.
- Independent review and follow-up covered the live removal check for independent devices, device confirmation, narrow-terminal rejection feedback and documentation of receiver draining. The wire, CLI, environment and stored formats are unchanged.

## Workflow follow-up

- Sync all three deltas after review, preserving the 04 approval and conversion requirements. Verify the resulting main specs, archive the completed change and repeat strict validation.
