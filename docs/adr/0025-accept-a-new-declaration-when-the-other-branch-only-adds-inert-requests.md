# 0025. Accept a new declaration of a locked crate when the other branch only adds what cannot interact (amends ADR 0016 decision 3 and ADR 0020 decision 2)

- Status: Proposed
- Date: 2026-12-03

## Context

Rules C, M1 e and M2 compare the merged manifests with what each branch was resolved with. A plain registry declaration that one branch added and the other lacks passes when the other lockfile does not hold the crate (ADR 0016 decision 3), or holds it with the same entries and reachable packages (ADR 0020 decision 2). Otherwise the merge is refused with `FEATURES`.

Five reachable cases of the agent corpus are refused this way (issue #122, group 1):

| Case | What one branch does | What the other does |
| --- | --- | --- |
| al-10 | Adds `humantime` 2.4.0, new to the lockfile | Adds `humantime` 1.3.0 and `quick-error`, both new |
| al-13 | Declares `itoa = "=1.0.19"`, moving `itoa` | Adds `humantime` 2.4.0, new |
| al-14 | Declares `indexmap = "=2.14.2"`, moving `indexmap` | Declares `lazy_static`, already locked |
| bat-13 | Declares `itoa = "=1.0.19"`, moving `itoa` | Declares `lazy_static`, already locked |
| bat-14 | Declares `either = "=1.19.0"`, moving `either` | Declares `crc32fast = "=1.5.5"`, moving `crc32fast` |

`expected` holds each branch's packages as that branch locked them. al-10 differs from the description of the group: `humantime` is not locked before either branch; the entries "differ" only because the two branches hold different, incompatible versions under one name.

**Combining two resolutions is not safe in general.** A weak feature (`dep?/feature`) applies only when `dep` is also activated. One branch can bring in the weak feature (for example through the default features of a crate it adds) while the other activates `dep`. The combination then enables `feature` on `dep`, which can add edges that neither lockfile has, anywhere in the graph. Comparing the entries of the declared crate and of what it reaches does not detect this, and Cargo would reject the merged lockfile under `--locked`.

## Decision

This ADR adds a second way to pass the comparison, for merges in which the second branch cannot interact with the first one's resolution. ADR 0016 and ADR 0020 are not edited.

The feature comparisons of rules C, M1 e and M2 pass when, with one branch taken as A and the other as S, all of these hold:

1. **A's resolution is kept whole.** Every package of A's lockfile is in the merged set with A's checksum and dependency ids. A path package may have more ids than in A, only those of condition 4.
2. **Everything else is a closed addition.** Every other package of the merged set is a registry package that base and A lack, taken exactly as S has it, whose dependencies are all such packages too. It has no edge into anything A holds.
3. **The manifests add only plain declarations.** The merged manifests select what A's manifests select, except for plain registry declarations (no `features`, default features on, not `optional`) that S added and no `[features]` entry names. Nothing A's manifests declare is missing.
4. **Each added declaration is a closed addition or an inert request.** Its merged edge either points to a package of condition 2, or to a package that A and S hold with the same checksum and dependency ids and whose index entry, matched by name, version and checksum, has either no `default` feature or an inert one. A feature is inert when every item of its list is the name of another inert feature of the same crate: no `dep:`, no `/`, no implicit feature of an optional dependency.

Under these conditions the merged feature graph is A's, plus packages that only S's declarations reach and that reach nothing of A's, plus requests that activate nothing. No activation of one branch meets a weak feature of the other.

All other rules still apply: D, F, B1, C's dependents check, M2's other conditions, V1 to V6. If a condition fails for both choices of A, or cannot be checked (no manifests, no index entry where condition 4 needs one), the refusal stays `FEATURES`.

### Neighbors that stay refused

- The added declaration has `features`, `default-features = false` or `optional`, or is a git or path dependency, or a `[features]` entry names the crate.
- Both branches move a locked package (bat-14), or both change anything outside a closed addition.
- A package S adds depends on a package A holds, even a version both hold identically. Its feature requests on that package could activate more there.
- S declares a locked crate whose `default` feature enables an optional dependency or forwards to another crate, or whose entries differ between A and S.
- S removes a declaration, or changes any feature selection.

## Considered options

- Keep the refusal: safe, but it refuses the most common agent shape, `cargo add` of a crate already in the graph.
- Take the declared crate's closure from the declaring branch and require that the other branch did not change it: it resolves bat-14 too, but misses edges that weak features add outside the closure. Rejected.
- Refuse only when some package of the merged set has a weak feature that could add an edge (checked on the index tables): in every case of this group some package does, so it resolves none. Rejected.
- Compute the combined features from the index: this is Cargo's feature resolution; a mistake writes a wrong lockfile. Rejected.
- Require that the other branch cannot interact (this decision).

## Consequences

- Resolves al-10, al-13 and bat-13. **bat-14 stays refused.**
- **al-14 is not resolved by this rule alone.** It is also refused with R14 ("the target changed without a version move of the crate"): one branch's `cargo add` moved the `windows-sys` target of `dirs-sys`, `errno`, `miow`, `rustix`, `tempfile` and `winapi-util` between two versions already locked. That is a fifth reason, which no ADR of this group proposes to relax. al-14 needs both.
- Conditions 1, 2 and 4 were checked with a script against the lockfiles and index entries of the five cases: they hold for al-10, al-13, al-14 and bat-13 and fail for bat-14. Condition 3 was checked by reading the recipes, which add plain dependencies only. The rule itself has not been implemented.
- The registry index cache is read in one more situation. A cold cache refuses where condition 4 needs an entry.
- The comparisons that ADR 0016 and ADR 0020 already accept are not changed by this ADR, and they do not check weak features across the two branches either. That is a separate question for the owner.
- The code needs tests of the accepted cases and of each neighbor above, including a weak feature met by the other branch's optional dependency.

## References

- Issue #122; ADR 0008 decision 4 (M1 e, C); ADR 0016 decision 3; ADR 0020 decision 2; `docs/formats/cargo-lock.md` section 4.2.
- Cargo Book, [Features](https://doc.rust-lang.org/cargo/reference/features.html#dependency-features).
- Cases under `tests/fixtures/cargo-agent/`.
