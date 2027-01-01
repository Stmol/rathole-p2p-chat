## Context

The profile lock serializes changes. Durable consent remains authoritative after restart.

## Goals / Non-Goals

Preserve credentials and approval identity. Never auto-delete ambiguous migration files or skip snapshot validation.

## Decisions

Suppress scheduling and reservations per kind after failed withdrawal. Keep the clock state visible. Reserve all due targets in one transaction. Reuse owner checks on Unix. Install a committed candidate from a private temporary directory on the same filesystem.

## Risks / Trade-offs

Abrupt termination may leave private construction files. They never become input on restart. A failed durable Stop needs a warning and another Stop before restart.

## Verification and performance

On Apple Silicon macOS, a one-off debug test used a disposable SQLite database with independent device contacts and signed kind 0 evidence. It measured one transaction for 16 due targets (both kinds on eight relays), then 16 single-target transactions for their first eligible retries on the same connection. Setup, network work, approval and receipt processing were excluded. The same snapshot validation ran before and after each transaction.

| Contacts | Evidence rows | One round | 16 transactions |
| --- | --- | --- | --- |
| 10 | 100 | 119 ms | 1.83 s |
| 100 | 1000 | 1.09 s | 17.40 s |
| 256 | 2048 | 2.23 s | 36.07 s |

Single samples establish the cost of repeated validation in this fixture. They do not predict release latency. Full validation remains synchronous. Permanent tests check rollback and isolation without timing thresholds.
