## Context

The renderer estimates wrapping independently from Ratatui. The editor stores scalar offsets.

## Goals / Non-Goals

Preserve editing and delivery semantics. Avoid unrelated pedantic cleanup.

## Decisions

Use the locked Paragraph line_count with inner width because this version counts vertical padding only. Use extended grapheme boundaries for display. Keep index arithmetic wide. The approved filter behavior rejects invalid encoding before trace creation.

## Risks / Trade-offs

The rendered-line-info feature is unstable. Cover geometry with actual terminal rendering tests on upgrades.
