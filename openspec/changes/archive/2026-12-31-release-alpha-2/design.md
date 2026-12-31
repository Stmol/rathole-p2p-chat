## Context

GitHub main ends at alpha.1. The feature branch includes the alpha.1 files through a separate history starting from the same earlier revision.

## Goals / Non-Goals

Preserve both lines of history and the tested feature snapshot. Keep the existing prerelease channel.

## Decisions

Resolve duplicated changes against the feature snapshot and verify tree equality before changing version metadata. Publish an annotated tag only after the release commit reaches main.

## Risks

A mismatched tag or lockfile stops the build. Check the package version and CLI output locally and verify the published archives and checksums.
