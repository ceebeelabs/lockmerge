# 0026. Keep the higher of two compatible versions the branches add (amends ADR 0008 decisions 4 and 8)

- Status: Proposed
- Date: 2026-12-03

## Context

M1 reconciles two versions only when both branches bumped a crate that base holds. When each branch adds a crate new to the lockfile at a different compatible version, the merged set has both and V4 refuses (R8).

al-05, bat-03 and fd-05 (issue #122, group 2) have this shape. One branch adds `sha2` 0.11.1, which locks `digest` 0.11.3; the other adds `md-5` 0.11.0, which locks `digest` 0.11.2 (the recipe lowers it with `cargo update --precise`). In all three, `expected` holds only `digest` 0.11.3, and `md-5` depends on it. The expected lockfiles follow the corpus rule that the higher version is kept.

Moving `md-5` onto 0.11.3 re-points a package that was never resolved with that version. What shows that it is valid:

- `md-5`'s index entry requires `digest ^0.11`, which admits 0.11.3.
- The index entries of `digest` 0.11.2 and 0.11.3 list the same features and the same non-development dependencies, so one set of feature requests activates the same dependencies on both.
- The two lockfile entries have the same dependency ids, and everything reachable from them is the same in both lockfiles.

## Decision

This ADR adds one case in which V4 does not refuse. ADR 0008 is not edited.

It applies to a registry crate and a compatibility class in which base has no version, ours has exactly one, theirs has exactly one, and the two differ. Call the higher H, from branch S_H, and the lower L, from the other branch. The merge keeps H and re-points every edge into L to H only when all of these hold:

1. **Releases of one source.** Both come from the same registry source and neither is a prerelease.
2. **Same resolved entry.** H and L have the same dependency ids, and every package reachable from them is the same (id, checksum, dependency ids) in both lockfiles.
3. **Same index description.** The index entries of H and L, each matched by name, version and checksum as in ADR 0024, list identical `features` and `features2` tables, identical dependencies other than development dependencies (name, package, requirement, features, default features, optional, target, kind, registry) and identical `links`.
4. **Every dependent of L is a registry package that admits H.** Its own checksum-matched index entry lists the crate, and every non-development listing of it has a requirement H satisfies. A path or git dependent of L refuses.
5. **A dependent both branches hold** is, after L is re-pointed to H, the same entry in both.
6. **Features.** The merged manifests select what S_H was resolved with (M1 e, with ADR 0020).
7. **Nothing new is requested.** A weak feature of one branch's graph must not meet an activation of the other's (ADR 0025, context). Call the branch with L S_L. Every package of S_H's lockfile is in the merged set as S_H has it (a path package may gain the edges of S_L's new declarations). Each other package D of the merged set is a registry package that base and S_H lack, reached only by plain declarations S_L added in path manifests, with no other change to what the manifests select. For each D there is a registry package E of S_H, also declared plainly by a path package, such that D's and E's index entries have identical `features` and `features2`, every non-development dependency D lists is listed identically by E, and every edge of D, with L re-pointed to H, is also an edge of E. D then requests nothing that S_H's resolution did not already request.

L is removed and is not counted by R15 (as ADR 0016 decision 4 does for M1's lower version). V1 to V6 run on the result. Anything missing or unreadable refuses; the code stays R8.

This needs `features`, `features2` and the dependency fields of an index record, which `docs/formats/cargo-registry-index.md` does not pin today. It must pin them before code reads them.

### Neighbors that stay refused

- A dependent's requirement does not admit H (`=0.11.2`, `<0.11.3`).
- H's index entry differs from L's in any feature or non-development dependency, even one that looks unused.
- S_L adds a package with no such counterpart E in S_H: its features differ, it lists a dependency E does not, or a registry package requests it.
- S_L changes a package that S_H holds, or declares anything with a feature selection.
- H and L resolve to different dependencies, or any package below them differs.
- The index cache is absent, or lacks the entry of H, of L or of a registry dependent.
- A path package depends on L: the branch declared the crate itself, and the other branch was not resolved with that declaration.
- A git package depends on L.
- A prerelease, a git or path crate, two registry sources, or a branch with several versions in the class.
- The manifests are unavailable while a path package exists, or their text merge conflicts.
- Both branches declare the crate in one table with different requirements (bat-07 and fd-07): see ADR 0028.

## Considered options

- Keep R8: safe, but refuses every pair of branches that added a common new dependency at different times.
- Keep H on the lockfiles alone: a dependent's requirement is not in the lockfile, so nothing shows it admits H. Rejected.
- Check only the requirements (condition 4): H may map a feature the L side requests to a dependency that H's entry lacks. Rejected.
- Resolve features from the index to allow entries that differ: this is Cargo's feature resolution. Rejected for the same reason as in ADR 0024.
- Rely on conditions 1 to 6 alone: they compare L with H but say nothing about the other requests that now meet in one graph. Rejected.
- Require identical descriptions and entries, and no new request (this decision): no feature resolution, at the cost of refusing releases that changed anything.

## Consequences

- Resolves al-05, bat-03 and fd-05. Conditions 2 to 4, and the package and index parts of condition 7 (`md-5` is D, `sha2` is E), were checked against the three cases' files with a script; all hold. The recipes add plain dependencies only. Condition 7 is narrow: it accepts little beyond sibling crates such as these.
- Evidence for the rest of the pipeline: with `theirs` of the three cases rewritten by hand to use `digest` 0.11.3, the current driver accepts them with no false merge. No prototype of the rule itself was run.
- The registry index cache is read in one more situation. A cold cache refuses, so the result depends on the cache, but a missing cache only causes refusals.
- Removing a version a branch locked is new for crates that base lacks. Rule D is not involved: nothing goes below a version of base.
- The code needs tests of the accepted case and of each neighbor above.

## References

- Issue #122; ADR 0008 decisions 4 and 8; ADR 0016 decision 4; ADR 0024; `docs/formats/cargo-lock.md` sections 4.2 to 4.4; `docs/formats/cargo-registry-index.md`.
- Cases under `tests/fixtures/cargo-agent/`.
