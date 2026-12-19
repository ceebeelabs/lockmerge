# 0034. Let the merged manifests give a path package's `links` (amends ADR 0020)

- Status: Proposed
- Date: 2026-12-19

## Context

When both branches add packages, the early R15 check reads `links` from the registry index and refuses any added id that is not a registry package. The proof over the merged set (V6) already reads a path package's `links` from its merged manifest.

## Decision

The early check passes over added path ids and reads the index for added registry ids only. V6 then reads every path package's `links` from its merged manifest, together with all registry entries, and refuses a repeated value.

These stay refused: an added git id; a path package whose merged manifest is missing, unread or in conflict; two packages with one `links` value, path or registry. Tests must cover the accepted case and each of these.

The argument: V6 proves the property over the whole merged set, which the early check only anticipates. The manifest read is the one that set would be built from.

## Considered options

- Keep the refusal: safe, and refuses ordinary merges where a branch adds a crate to the workspace.
- Leave path ids to V6 (this decision).

## Consequences

Resolves rust-lang-cargo 80faef77cb26. A collision that involves a path package is now found by V6 rather than at once.

## References

Issue #86; docs/05-git-clean-regressions.md; ADR 0008 decision 15; ADR 0020.
