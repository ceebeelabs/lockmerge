# 0037. Accept a new workspace crate that cannot interact (amends ADR 0010 decision 4 and ADR 0016 decision 3)

- Status: Proposed
- Date: 2026-12-19

## Context

A branch that adds a workspace crate has a `Cargo.toml` that base and the other side lack. The driver treats a manifest missing on any side as unavailable, although git's own merge takes the added file. The selection comparisons then also see a new `members` entry and new declarations.

## Decision

1. The merged manifest of a path is the adding side's file when base and the other side lack it, and neither side deletes any `Cargo.toml` of base (so no rename can carry the other side's edits elsewhere). This test runs without rename detection.
2. The comparisons accept, for the other side: the new `members` entry for that crate, and new plain declarations of that crate by path. The new crate's name must be in neither base nor the other side's lockfile.
3. Every declaration in the new manifest must be inert for the other side: it names a package the other side does not lock, or it is a plain declaration of a package both lock with the same entry, whose `default` feature is absent or inert (ADR 0025 condition 4, applied to path packages too). No `[features]` entry of the new crate names a dependency the other side locks.

All other rules, including ADR 0030's check, still apply.

These stay refused: a manifest missing on one side but present in base; a deleted or renamed `Cargo.toml`; a path added on both sides; a new crate that enables a feature of a package the other side holds; a held package whose entries differ; a new glob or an `exclude` change. Tests must cover the accepted case and each of these.

The argument: under these conditions the new crate adds packages only the adding branch reaches, and requests nothing new of the other branch's packages.

## Considered options

- Part 1 alone: was not seen to resolve a case.
- Accept any new crate and rely on ADR 0030: the new crate's feature requests could reach versions its branch never resolved. Rejected.
- The closed, inert addition (this decision).

## Consequences

Resolves nushell 7b2116dc290f in the measurement. The throwaway code was much looser (any `members` difference, any new path declaration of an unlocked name, no rename or default-feature test), so whether that case meets the conditions above is not verified. nushell 41366f6cc445 and 51e48bee53ba stay refused.

## References

Issue #86; docs/05-git-clean-regressions.md; ADR 0010; ADR 0016; ADR 0025; ADR 0030.
