# Design

## Context

The repository checks in three tool integrations. The new CLI supports project and global installation and shared skill directories.

## Goals / Non-Goals

Keep project skills portable and generated. Preserve other projects and personal skills.

## Decisions

Use the project scope and core profile. Check the migration in an isolated project first because a default update can propose global writes. Keep the three selected clients. Verify generated link targets, legacy cleanup and repeatability. Document a pinned invocation so a different global version cannot silently regenerate old files.

## Risks / Trade-offs

A checkout without symlink support can lose linked skills. Regenerate through the documented project command on a supported filesystem.
