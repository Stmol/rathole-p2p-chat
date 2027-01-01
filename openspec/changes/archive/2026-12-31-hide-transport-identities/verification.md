# Verification

Signed development clients ran in separate PTYs with isolated homes on one Mac. The harness prepared loopback Nostr settings and direct-only Iroh before the journey. CLI use was confined to fixtures and technical checks. DNS and clipboard tests used substitutes. The system clipboard, public publication, shipped relay availability and a second physical Mac were outside this run.

| Step | Observed result |
| --- | --- |
| 1 | Alice and Bob entered names in Welcome. Neither published before consent. |
| 2 | Both approved local publication and read their npubs on screen. Tests checked copy payloads independently. |
| 3 | Both used Add friend. A separate Link run preserved the stage 07 contact ID and alias. Repeated discovery and conversion runs covered cancel, self, duplicate, draft and transcript retention. Raw peer input failed before search. |
| 4 | Both directions worked in one conversation per friend. Six PTYs yielded 2,012 snapshots (1,544 + 468) at 176×50, 40×12 and 24×7 without generated full, wrapped or abbreviated endpoint IDs or retired controls. |
| 5 | Restart retained contacts and relay settings. Message history remains session-local. |
| 6 | The loopback relay disconnected on an actual REQ. Devices unavailable appeared and both direct messages arrived. |
| 7 | A third profile kept its endpoint after CLI linking and restart. Account stdout matched the owner npub and newline exactly. Alice approved one Bob contact with two devices in the TUI. Five distinct socket writes produced four receipts and one Unconfirmed while Bob was suspended. No retry reached the linked device. A separate manual send reached it. After CLI withdrawal, TUI refresh and approval, restart showed one contact with only the owner device authorised. |

## Review and regressions

Stage 09 exposed a peer embedded in HOME. At widths 40 and 176 the revised startup omitted both path and ID across invalid Iroh and Nostr URLs, marker, roster, lock, duplicate contact and logging failures. Restoring the original public record allowed migration with the same npub. Independent review and rechecks covered indexed startup causes, marker and roster errors, consent withdrawal despite settings write failure, rollback, the device removal label and documentation. No outstanding issue from that review remained.

Formatting, locked all-target all-feature Clippy with warnings denied, locked all-target all-feature tests (445 library and 15 other), offline locked all-target all-feature check on Rust 1.91.0, strict OpenSpec validation and Git whitespace checks passed. Strict signature verification passed with access to the system trust store.

The Unreleased changelog now matches the Profile shortcut and offline account command. Released entries were unchanged. `git diff --check` passed.
