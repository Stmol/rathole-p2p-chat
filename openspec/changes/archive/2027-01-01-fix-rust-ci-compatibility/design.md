## Context

PR 8 requires stable and Rust 1.91 compatibility.

## Goals / Non-Goals

Preserve linearization points and verify withdrawal independently of SQLite ordering.

## Decisions

Retry with the observed value, checking capacity or overflow before every attempt. Keep the queue admission and handshake counter policies separate.

## Risks / Trade-offs

Spurious failures retry without changing counters. Run the existing concurrency suite and repeat the two-relay test.
