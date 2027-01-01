## Context

The release workflow runs on a separate tag push.

## Goals / Non-Goals

Describe the source version and safe upgrades without claiming archives are published.

## Decisions

Link the release index and require the matching version. Preserve all prior release entries.

## Risks / Trade-offs

The previous binary cannot read migrated profiles. Highlight the one-way upgrade before download instructions.
