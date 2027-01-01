# Design

## Context

Normal input routes friend shortcuts before panel handling. Footer hints depend on focus and width. The discovery page always advertises removal. Transitioning to review resets selection, and submitting consumes the review before the writer replies.

## Goals / Non-Goals

Keep navigation local to the TUI. Preserve the writer's authority over both policies and the existing review visibility checks. No change to network effects or persisted data.

## Decisions

- Pass the active tab through typed TUI context for input and hints. Focus alone cannot distinguish the two sidebar tabs. Preserve modal and insert precedence. Derive discovery removal availability from the selected row's origin.
- Carry the return location through review and pending Apply. Rebuild the editor from the writer's confirmed snapshot, including the current revision and available actions. Reusing the old menu would retain obsolete targets. Preserve the selected row and Iroh action where available. After deletion use the row at that position, then the previous row, then the empty state.
- Give error and warning views priority over navigation. Discard obsolete reviews and respect shared edit blocks. Unrelated settings updates must not reopen an editor.
- Deliver the confirmed snapshot and `warning: Option<String>` together in one `SettingsApplied` command for both Iroh and Nostr. Review identified that a separate warning from a previous Apply could complete the next pending edit.
- Cancel the pending return to the editor if the user opens a different menu. The confirmed settings still take effect without replacing the newer menu.

## Risks / Trade-offs

- Stale selection after removal → exercise repeated edits on non-first and last rows.
- Hidden warnings or clipped hints → check rendered outcomes and both footer widths.
