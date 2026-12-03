# 0027. Let M1 accept a dependency the higher version cannot have, and compare only its dependents (amends ADR 0008 decision 4 and ADR 0024)

- Status: Proposed
- Date: 2026-12-03

## Context

Both branches bump one crate to different compatible versions and M1 fails (issue #122, group 3):

| Case | Ours, theirs | M1's reason | `expected` |
| --- | --- | --- | --- |
| al-22 | `log` 0.4.34, 0.4.30 (base 0.4.28) | 0.4.34 lacks `serde`, which base's entry has | `log` 0.4.34, depending on `serde_core` only |
| al-23 | `serde_json` 1.0.149, 1.0.154 (base 1.0.145) | 1.0.154 lacks `ryu`, which base's entry has | `serde_json` 1.0.154, without `ryu` |
| al-28 | `itoa` 1.0.19, 1.0.17 (base 1.0.15) | `dirs-sys` "differs in more than itoa" | `itoa` 1.0.19; `dirs-sys` as the 1.0.19 branch has it |

**al-23.** The index entry of `serde_json` 1.0.154 has no dependency named `ryu` in any form. ADR 0024 accepts exactly this for a one-sided bump, but does not apply to M1.

**al-22.** The index entry of `log` 0.4.34 names `serde` once, as a development dependency. Cargo does not propagate the development dependencies of a dependency (the Cargo Book, "Development dependencies"), and `expected` shows `log` 0.4.34 without an edge to `serde` although `serde` is in the lockfile. In the saved corpora, none of the dependency edges of the 10,397 distinct registry entry and edge-set pairs matched to an index record is explained only by a development dependency. ADR 0024 decision 2 counts a dependency of any kind, so it would refuse al-22 even in a one-sided bump.

**al-28.** `dirs-sys` has no edge into `itoa`. It differs because one branch's `cargo add` moved its `windows-sys` target. The code compares every shared non-path package, although the point of the condition is that taking a dependent's entry from the higher side loses nothing. It is a check of the implementation; ADR 0008 does not state it.

## Decision

This ADR amends M1 and ADR 0024. Neither ADR 0008 nor ADR 0024 is edited.

1. **Dropped dependencies in M1.** M1's dependency carry (F) accepts a higher version H that lacks a dependency name of base's or the lower version's entry when H's index entry, matched by name, version and checksum, has no dependency of that name that could produce an edge (decision 2). Every missing name must pass. A missing or unreadable entry refuses, as in ADR 0024 decision 3. All other conditions of M1 (a to e) are unchanged: H's entry still comes from a branch resolved with the merged features.
2. **Development dependencies do not count.** For rule F, in M1 and in a one-sided bump, a record of a registry package whose `kind` is `dev` is ignored. Normal and build dependencies count as before: optional, target-specific (also a target that never matches), renamed or for any feature, by `name` or `package`. A `kind` other than absent, `null`, `normal`, `build` or `dev` makes the record unreadable. The format document must pin `kind` before code reads it. Path and git packages are not affected.
3. **Only dependents are compared.** M1's "differs in more than the crate" condition applies to the registry and git packages that have an edge into a version of the crate in ours or theirs. Any other package is left to the per-id rules, which accept or refuse its change as they do without M1.

### Neighbors that stay refused

- H lists the missing name as a normal or build dependency in any form (optional, target-specific, renamed, for a feature).
- H's index entry is missing or unreadable, or the cache is absent.
- A dependent of the crate differs between the branches in more than its edges into the crate.
- A package that is not a dependent and was changed differently on both branches, or changed on one side in a way the per-id rules refuse.
- Everything M1 already refuses: another compatibility class, a prerelease, a requirement or a dependent that H does not satisfy, different feature selections.

## Considered options

- Keep M1 as it is: safe, but refuses two branches that updated the same crate across any release that dropped a dependency.
- Apply ADR 0024's exception to M1 without decision 2: resolves al-23 but not al-22.
- Ignore the dropped name without reading the index, because H's own resolution lacks it: H's branch may not enable a feature the other branch needs, which is what F guards. Rejected.
- Ignore optional dependencies too: features decide them, and judging that is feature resolution. Rejected.
- Remove the "differs in more than" condition: a dependent's other change would be taken from one side without any check. Rejected.

## Consequences

- Resolves al-22 and al-23.
- **al-28 is not resolved by this rule alone.** Decision 3 moves `dirs-sys` and the others to the per-id rules, which refuse them with R14 ("the target changed without a version move of the crate"), the same fifth reason as in al-14 (ADR 0025). al-28 needs both.
- Decision 2 also widens one-sided bumps. It removes one of the refusals of al-06 (`log`), a git-clean regression that R14 still refuses.
- Evidence: a throwaway prototype that dropped M1's dependency carry entirely (looser than decision 1) and applied decision 3 took the agent corpus from 19 to 21 of 32 with no false merge, and left al-28 with only R14. The index entries of `log` 0.4.34 and `serde_json` 1.0.154 were read to check decisions 1 and 2.
- The code needs tests of the accepted cases and of each neighbor above.

## References

- Issue #122; ADR 0008 decision 4; ADR 0024; `docs/formats/cargo-lock.md` section 4.2; `docs/formats/cargo-registry-index.md`.
- Cargo Book, [Development dependencies](https://doc.rust-lang.org/cargo/reference/specifying-dependencies.html#development-dependencies).
- Cases under `tests/fixtures/cargo-agent/`.
