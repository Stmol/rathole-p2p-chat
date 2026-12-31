# Design

## Context

Discovery, network admission and rendering run independently. See the three related transport changes and PLAN.md §§17–18 for the original observations.

## Goals / Non-Goals

Keep public interfaces and wire semantics. No offline outbox, firewall automation, or inference of remote presence.

## Decisions

Use Iroh's mDNS service only in direct-only mode with local address filtering and authenticated allowlist admission. Stage and verify the host build before replacing the signed macOS client. Make compiler target selection explicit to avoid launching stale output.

Keep the submitted editor separate from later edits. On refusal preserve both documents without combining them. Refresh relay actions with configuration replacement. Validate public relay input before persistence and omit untrusted URL values from edit logs.

Reconcile confirmed closure before dispatch and timed release. Count only primary loss toward retries. Reset stall evidence on observed route changes. Preserve short relay outages using a cumulative observation on the existing health channel. Keep the original deadline and never retry an uncertain exchange.

## Risks / Trade-offs

Network loss after a write makes the outcome uncertain. Report Unconfirmed. Multicast and OS approval remain environmental prerequisites. Tests cover local peers and controlled outages only.
