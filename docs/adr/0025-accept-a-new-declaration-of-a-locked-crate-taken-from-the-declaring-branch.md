# 0025. Accept a new declaration of a locked crate when its packages come from the declaring branch (amends ADR 0016 decision 3 and ADR 0020 decision 2)

- Status: Proposed
- Date: 2026-12-03

## Context

Rules C, M1 e and M2 compare the merged manifests with what each branch was resolved with. A plain registry declaration that one branch (the declaring branch) added and the other lacks passes when the other lockfile does not hold the crate (ADR 0016 decision 3), or holds it with the same entries and reachable packages as the declaring branch (ADR 0020 decision 2). Otherwise the merge is refused with `FEATURES`: the other branch was not resolved with the declaration, and its packages may lack what the declaration's default features pull in.

Five reachable cases of the agent corpus are refused this way (issue #122, group 1):

| Case | New declaration | What `expected` takes |
| --- | --- | --- |
| al-10 | `humantime` 2.4.0 on one branch and 1.3.0 on the other, in different members | Both versions, each with its branch's packages (1.3.0 with `quick-error` 1.2.3) |
| al-13 | `itoa = "=1.0.19"`; the other branch holds 1.0.15 | `itoa` 1.0.19; its dependents move to it |
| al-14 | `indexmap = "=2.14.2"`; the other holds 2.11.4 | `indexmap` 2.14.2 with `hashbrown` 0.17.1 |
| bat-13 | `itoa = "=1.0.19"`; the other holds 1.0.18 | `itoa` 1.0.19; its dependents move to it |
| bat-14 | `either = "=1.19.0"` on one branch, `crc32fast = "=1.5.5"` on the other | Both newer versions |

In every case the merged lockfile holds the declared crate, and everything reachable from it, exactly as the declaring branch's lockfile does. That branch's resolution had the declaration in force, so those entries already include what it pulls in. al-10 differs from the description of the group: `humantime` is not locked before either branch; the entries "differ" only because the two branches hold different, incompatible versions under one name.

## Decision

This ADR adds a second way to pass the comparison. It applies to a declaration that ADR 0020 decision 2 refuses because the entries differ. ADR 0016 and ADR 0020 are not edited.

Call the declaring branch A and the other S. The declaration must be a plain registry declaration: no `features`, default features on, not `optional`. The roots are the packages of that crate name that a path package depends on in A's lockfile; there must be at least one. The closure is the roots and every package reachable from them in A's lockfile. The comparison passes when all of these hold:

1. **The merged set takes A's closure.** The merged lockfile holds every package of the closure with exactly A's checksum and resolved dependency ids.
2. **S did not change a closure package.** For each, S's lockfile lacks that id, or has its entry as base has it or as A has it.
3. **S did not change a compatible version.** Every other package S holds with the name, source and compatibility class of a closure package is base's entry, unchanged.
4. **S gained no edge into the closure.** No registry or git entry of S has an edge that base's entry lacks, into a closure package or a compatible version of one, unless A's entry of the same id has that edge too. A package base lacks gains all of its edges.

Condition 1 needs the merged set, so the comparison is settled after the per-id decisions and before the result is accepted. All other rules still apply: D, F, B1, C's dependents check, V1 to V6. If a condition fails or cannot be checked, the refusal stays `FEATURES`.

### Neighbors that stay refused

- The declaration has `features`, `default-features = false` or `optional`, or is a git or path dependency, or a `[features]` entry names the crate.
- The merged set takes S's version, or a third entry, for any closure package.
- S changed a closure package, for example a feature S enabled added a dependency to a transitive crate of the declared one.
- S moved or changed a compatible version of a closure package (both branches bumped it: that is M1's or ADR 0026's business).
- S added a registry crate that depends on a closure package.
- The manifests cannot be read (R14).

## Considered options

- Keep the refusal: safe, but it refuses the most common agent shape, `cargo add` of a crate already in the graph.
- Compare only the crate's own entry, not its closure: a default feature can forward into a transitive crate (the reason ADR 0020 compares closures). Rejected.
- Pass whenever the other branch left the crate as base has it, without condition 1: nothing shows that the merged set holds what the declaration was resolved to. Rejected.
- Compute the features the declaration enables from the index: this is Cargo's feature resolution; a mistake writes a wrong lockfile. Rejected.
- Require the closure to come from the declaring branch unchanged by the other (this decision).

## Consequences

- Resolves al-10, al-13, bat-13 and bat-14.
- **al-14 is not resolved by this rule alone.** It is also refused with R14 ("the target changed without a version move of the crate"): one branch's `cargo add` moved the `windows-sys` target of `dirs-sys`, `errno`, `miow`, `rustix`, `tempfile` and `winapi-util` between two versions already locked. That is a fifth reason, which no ADR of this group proposes to relax. al-14 needs both.
- Evidence: a throwaway prototype that approximated conditions 2 and 3 (not 1 or 4) took the agent corpus from 19 to 23 of 32 with no false merge and left al-14 with only R14. Conditions 1 to 4 were checked against the cases' lockfiles with a script; all hold.
- Assumption carried over from ADR 0016 decision 3 and not proven here: a weak feature (`dep?/feature`) enabled by one branch cannot combine with a dependency the other activated to add an edge that neither lockfile has. Cargo's `--locked` check in CI is the backstop.
- The code needs tests of the accepted case and of each neighbor above.

## References

- Issue #122; ADR 0008 decision 4 (M1 e, C); ADR 0016 decision 3; ADR 0020 decision 2; `docs/formats/cargo-lock.md` section 4.2.
- Cases under `tests/fixtures/cargo-agent/`.
