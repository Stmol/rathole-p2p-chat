## Why

Character counts can hide chat metadata or the insertion cursor. Menu navigation narrows indices and trace configuration can silently discard invalid Unicode.

## What Changes

Measure wrapped cards and grapheme windows in cells, preserve menu index range and reject non-Unicode trace filters. Scope is limited to these four findings.

## Capabilities

### Modified Capabilities

- terminal-session: chat geometry and context navigation.
- application-configuration: enforce trace filter parsing.

## Impact

TUI, trace startup and existing locked Rust dependencies. No protocol or storage changes.
