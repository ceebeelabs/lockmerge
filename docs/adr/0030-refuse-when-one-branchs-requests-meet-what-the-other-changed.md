# 0030. Refuse when one branch's feature requests meet what the other changed (amends ADR 0008 decision 4, ADR 0016 decision 3 and ADR 0020 decision 2)

- Status: Accepted
- Date: 2026-12-04

## Context

ADR 0025 noted that the comparisons of ADR 0016 decision 3 and ADR 0020 decision 2 do not check weak features (`dep?/feature`) across the branches, and issue #127 asked whether that can produce a wrong merge.

**Weak features alone cannot.** The Cargo Book describes `?` as applying only when something else enables the dependency. That describes which features are built. The resolver that writes `Cargo.lock` is different: in Cargo 1.96.0 (crate `cargo` 0.97.0, `src/cargo/core/resolver/dep_cache.rs`) `require_value` says "Weak features are always activated in the dependency resolver", and `require_dep_feature` adds the dependency with the feature whether or not `?` is present. `resolve_features` computes edges from one request at a time. So the branch that asks for `dep?/feature` already has the edges in its own lockfile, and with the same versions, two sets of requests give the union of their edges and nothing more. This was read from the source, not run.

**A wrong merge is possible today all the same.** A request, weak or not, is only resolved against the versions of the branch that made it. The comparisons accept merges that keep one branch's request and the other branch's version. In each example, the path package `app` depends on the registry crate `client`, which depends on `store`; `client` has `extra = ["store/x"]`; `x = []` in `store` 1.0.0 and `x = ["dep:codec"]` in 1.0.1.

| Case | One branch | The other | lockmerge writes | Cargo needs |
| --- | --- | --- | --- | --- |
| 1 | Adds `server = "1"`, which asks for `client/extra` | `cargo update -p store` to 1.0.1 | `store` 1.0.1 without `codec` | `store` -> `codec` |
| 2 | Updates `server` to a release that asks for `client/extra` | `cargo update -p store` | the same | the same |
| 3 | Updates `server` to a release that stops asking (base asks) | `cargo update -p store`, which locks `codec` | `store` 1.0.1 with `codec` | no `codec` |

All three were run against the current code with synthetic lockfiles and index entries: lockmerge merged each, in both branch orders. What Cargo needs follows from the feature rules; Cargo was not run on them. Cases 2 and 3 change no manifest.

Case 1 passes through ADR 0016 decision 3: its reason, that a new plain declaration of a crate the other lockfile lacks "can only add a package nothing else of the side's lockfile depends on", does not hold, because the new package can ask for features of packages that are already there. Cases 2 and 3 pass rule C (ADR 0008 decision 4), which looks only at direct dependents of the moved crate. The identical-entry comparison of ADR 0020 decision 2 covers the declared crate's own closure and is not what fails here.

## Decision

The comparisons stay. A merge must also pass this check, in the fallback too, and is otherwise refused with `FEATURES`. If a starting point depends on a manifest that cannot be read, the merge is refused. Take each branch in turn as X and the other as S.

1. **What X newly asks for.** Start from every registry or git id X has and base lacks, every target X added to a package of base, and the target of every declaration or `[features]` entry that X added or changed in a path manifest. Check each starting point and every package reachable from it in X's lockfile, by full id. If base has that id and S does not, refuse: S removed it or moved it to another version, and nothing proves that X's requests hold on what replaced it. If S changed the entry under the same id, the merged entry must still have every dependency id X's entry has, version and source included. A version that M1 drops is not a starting point; reaching it from one refuses.

   In cases 1 and 2, X's `client` points to `store` 1.0.0 and the merged `client` to 1.0.1, and X's `store` 1.0.0 is gone on S. Either one refuses. That the new `store` entry lacks no dependency X's old one had proves nothing: 1.0.1 may need more for the same feature.
2. **What X stopped asking for.** Start from every registry or git id of base that X lacks and every target X removed. No package reachable from these in base may have been moved by S to a new id that X lacks, or have gained an edge only on S. A crate M1 settles, which both branches moved, does not count.

The argument: by the union property above, a request is fully resolved by its branch if every package it reaches keeps that branch's version and targets; extra edges are the other branch's own requests. A withdrawn request can leave a stale edge only on a package it reached.

No separate weak-feature check is added.

## Considered options

- Confirm the two decisions as they are, since weak features cannot combine: leaves the three wrong merges. Rejected.
- Narrow only ADR 0016 decision 3: closes case 1, not 2 or 3. Rejected.
- Require ADR 0025's conditions (one lockfile kept whole, the other only closed additions) for every merge of two branches: sound, but refuses most merges where both branches move something. Rejected.
- Compute features from the index: this is Cargo's resolver; a mistake writes a wrong lockfile. Rejected.
- Stop the walk at packages whose index entry shows features cannot change their edges: accepts more, needs the cache, and resolves no further corpus case today. Left for later.
- The reachability check above (this decision).

## Consequences

- **Until this or another fix is implemented, lockmerge can write a wrong lockfile.**
- Measured with a throwaway implementation: the three examples are refused in both orders; the real corpus keeps its 10 resolved cases and the agent corpus its 44, with the same regressions. It left out the manifest starting points of condition 1 and the refusal for unreadable manifests, and did not check path packages the walk reaches, so the real cost can be higher. It was not measured together with ADR 0029.
- Merges that were correct are refused when the walk meets a change that features would not in fact affect.
- The argument depends on Cargo resolving weak features as strong ones. If a Cargo release stops doing that ([rust-lang/cargo#10801](https://github.com/rust-lang/cargo/issues/10801), cited from memory and not checked), weak features must be revisited.
- ADR 0025 stays valid: its conditions are stricter than this check needs. Its context says a weak feature met by the other branch's activation can add an edge neither lockfile has; for `Cargo.lock` that is not so in Cargo 1.96.0.
- The completeness of the check is an argument, not a proof tested against Cargo. M1's dropped version also withdraws requests; this relies on M1 refusing shared dependents that differ elsewhere.
- The code needs tests of the three examples, of a neighbor of each that still merges, and of a path reaching a version M1 drops.

## References

- Issues #122 and #127; ADR 0008 decision 4; ADR 0016 decision 3; ADR 0020 decision 2; ADR 0025.
- Cargo Book, [Features](https://doc.rust-lang.org/cargo/reference/features.html#dependency-features).
- `cargo` 0.97.0 on crates.io, `src/cargo/core/resolver/dep_cache.rs`.
