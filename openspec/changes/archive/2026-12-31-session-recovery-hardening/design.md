# Design

## Context

The delivery deadline includes time in the queue. A selected path can remain visible during a relay outage. See the proposal and PLAN.md §§16–18 for paired observations.

## Goals / Non-Goals

Bound recovery and preserve exactly one outcome per accepted request. Keep presence, durable storage and protocol changes outside this work.

## Decisions

Use the transport plan to choose the dial budget. Bind the stall baseline to the exchange connection and selected path. Keep a separate session loss window for missing selection and absent decoded progress. On unknown outcomes retire only the affected connection. A confirmed close can promote a live standby. Retain unstarted commands under their original deadline while recovery is pending.

Observe home-relay health separately because a relay flap can coexist with a working direct path. Correlate health with stalls for diagnosis without redialing solely on relay transitions.

## Risks / Trade-offs

Unrelated receive traffic can mask one-way loss until the delivery deadline. Blind replay would duplicate accepted text, so recovery only applies to subsequent exchanges.
