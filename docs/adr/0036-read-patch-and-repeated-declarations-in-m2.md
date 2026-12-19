# 0036. Read `[patch]` and repeated declarations in M2 (amends ADR 0008 decision 5 and ADR 0018)

- Status: Proposed
- Date: 2026-12-19

## Context

M2 matches each merged edge to a declaration, and refuses two shapes that are ordinary Cargo:

- a registry declaration whose edge is a git package, because `[patch.crates-io]` redirects it;
- one package declared twice with different requirement text, commonly a path with a `version` in `[dependencies]` and without one in `[dev-dependencies]`.

## Decision

1. A git edge satisfies a registry declaration only if the merged root manifest's `[patch.crates-io]` entry for that crate names the edge's git URL and reference, `[patch]` is the same in ours and theirs, the version satisfies the declared requirement, and the package's entry is the same in base, ours and theirs (the existing condition for a git edge).
2. Several declarations of one package are accepted only if they have the same source and the edge satisfies every requirement among them.

These stay refused: a different URL or reference; a `[patch]` that differs between the sides; a patched entry that differs between inputs; a patch of another registry; declarations with different sources; an edge that fails any one requirement; a crate resolving to two versions. Tests must cover each accepted case and each of these.

The argument: the lockfile has one edge for the name, so every declaration of it was resolved to that one package, and each condition checks what Cargo requires of that resolution.

## Considered options

- Keep refusing: safe.
- Check each declaration and the patch exactly (this decision).

## Consequences

Needed for nushell 77fc10a6825b, with ADRs 0033 and 0035. Measured with throwaway code that skipped the conditions on URL, reference, version and identical entry; whether 77fc10a6825b meets them all is not verified. lapce 849ac6753fe9 passes this point and is then refused by R15.

## References

Issue #86; docs/05-git-clean-regressions.md; ADR 0008 decision 5; ADR 0018.
