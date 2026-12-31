# Design

## Context

The investigation compares two local networks behind one public address before and after a client restart.

## Goals / Non-Goals

Preserve evidence of stale candidate reuse. Do not edit the source logs or change runtime logging.

## Decisions

Use local-1, local-2 and public for addresses and retain the original UDP port numbers and timing.

## Risks / Trade-offs

The public record cannot reconstruct the network topology. Local traces are still required for packet-level correlation.
