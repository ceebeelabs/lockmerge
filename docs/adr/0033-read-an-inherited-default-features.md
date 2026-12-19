# 0033. Read an inherited `default-features` (amends ADR 0016 decision 3)

- Status: Accepted
- Date: 2026-12-19

## Context

A dependency with `workspace = true` is unread (R14) if it has any key other than `features` and `optional`. Real workspaces also write `default-features`. Cargo (crate `cargo` 0.91.0, `inner_dependency_inherit_with`, read and not run) applies it as follows: member `true` over workspace `false` turns default features on; member `false` over workspace `true` or unset is ignored with a warning, or is an error in edition 2024; otherwise the workspace value stands.

## Decision

An inherited declaration may carry `default-features`. Its effective value is:

- member `true`: on;
- member `false` and workspace `false`: off;
- member unset: the workspace value.

Member `false` over a workspace value of `true` or unset stays unread: what it means depends on the edition. Every other extra key, and the spelling `default_features`, stays unread.

The argument: each accepted form has one meaning in every edition, so the selection comparisons see exactly what Cargo sees. Tests must cover each accepted form and each neighbor.

## Considered options

- Ignore the member key as older editions do: wrong for edition 2024. Rejected.
- Read the three unambiguous forms (this decision).

## Consequences

Resolves nushell 5ed783164d8d, and removes one blocker of nushell 77fc10a6825b and of the ruff cases, which stay refused. Measured with throwaway code that did not refuse the `false` over `true` neighbor.

## References

Issue #86; docs/05-git-clean-regressions.md; ADR 0016.
