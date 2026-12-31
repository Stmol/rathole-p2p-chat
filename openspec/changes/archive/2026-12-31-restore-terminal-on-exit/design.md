## Context

Terminal setup changes stdout before Ratatui has a usable backend.

## Goals / Non-Goals

Keep cleanup independent of backend construction. Process abort and forced termination are outside the contract.

## Decisions

Scope a guard around setup and the loop. Explicit cleanup returns errors while Drop covers unwinding without a global panic hook. Issue each Crossterm command separately because a failed command skips the rest of a batch.

## Risks

A broken output stream can prevent physical restoration. Attempt independent steps and retain operation names and errors.
