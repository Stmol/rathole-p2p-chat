# terminal-session Specification

## Purpose

Return control to a usable shell after the TUI exits, including failed startup and panic unwinding.

## Requirements

### Requirement: Restore the terminal after a session

Once raw mode has been enabled, the client SHALL attempt to disable bracketed paste, leave the alternate screen, show the cursor and disable raw mode on every return and during panic unwinding.

#### Scenario: Startup fails after switching screens

- **WHEN** terminal initialization fails after entering the alternate screen
- **THEN** the client attempts all restoration steps before returning the startup error

#### Scenario: A session unwinds

- **WHEN** a panic unwinds through the session
- **THEN** the client attempts restoration and the panic continues

#### Scenario: Cleanup fails

- **WHEN** one restoration step fails on a normal or error return
- **THEN** the client attempts the remaining steps and reports the cleanup failure alongside any session error

### Requirement: Chat cell geometry and context selection

The terminal SHALL measure chat cards with the rendered word wrapping, crop drafts at grapheme boundaries, keep a fitting cursor visible and wrap context selection without narrowing indices.

#### Scenario: Wide text
- **WHEN** a wide body wraps and the card fits
- **THEN** the metadata remains visible below the body

#### Scenario: Draft overflow
- **WHEN** a draft exceeds the available cells
- **THEN** the insert window reserves space for the cursor and normal mode shows the fitting suffix

#### Scenario: Menu boundary
- **WHEN** the selection moves up from the first item
- **THEN** the last item is selected
