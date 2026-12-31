## Why

Failure during TUI startup can leave the shell on the alternate screen with bracketed paste enabled. An error during shutdown can also prevent later cleanup steps.

## What Changes

- Restore terminal modes on partial startup, loop exit and panic unwinding.
- Surface cleanup failures alongside any original error.

## Capabilities

### New Capabilities

- `terminal-session` covers the shell state after a TUI session.

### Modified Capabilities

None.

## Impact

Only the TUI lifecycle changes. Dependencies, CLI, storage and protocol stay unchanged.
