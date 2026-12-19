# 0035. Leave dev-dependency edges out of the cycle check (amends ADR 0016 decision 3)

- Status: Proposed
- Date: 2026-12-19

## Context

M2 refuses a combination that makes a dependency cycle, because the lockfile does not show which edges are dev-dependencies. The manifests do. Cargo's `check_cycles` (crate `cargo` 0.91.0, `core/resolver/mod.rs`, read and not run) follows only transitive, that is normal and build, dependencies.

## Decision

The cycle check skips an edge from a path package to a name when the merged manifest of that package declares the name in dev-dependency tables only, including target-specific ones. Edges of registry and git packages are all followed.

These stay refused: a cycle through normal or build edges, optional or target-specific ones included; a name declared both as a dev and as a normal or build dependency; a package whose merged manifest is not read. Tests must cover the accepted case and each of these.

The argument: a skipped edge is one Cargo itself does not follow when it looks for cycles.

## Considered options

- Keep following every edge: safe, and refuses workspaces that test through a dev-dependency cycle.
- Use the declaration kind (this decision).

## Consequences

Needed for nushell 77fc10a6825b, together with ADRs 0033 and 0036, and removes a blocker in biome cases, which stay refused.

## References

Issue #86; docs/05-git-clean-regressions.md; ADR 0008 decision 5; ADR 0016.
