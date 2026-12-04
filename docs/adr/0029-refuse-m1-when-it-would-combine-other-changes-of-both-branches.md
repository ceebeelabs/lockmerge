# 0029. Refuse M1 when it would combine other changes of both branches (amends ADR 0027 decision 3)

- Status: Proposed
- Date: 2026-12-04

## Context

ADR 0027 decision 3 compares only the dependents of the crate and leaves every other package to the per-id rules. The earlier comparison of all shared packages also refused merges that combine two resolutions, which is not safe in general (ADR 0025, context).

Example: `app` depends on `a` and `b`, and every version of both depends on `bridge`. Ours has `a` 1.0.2 and `b` 1.0.1, theirs `a` 1.0.1 and `b` 1.0.2. Only `a` 1.0.2 requests `bridge`'s weak feature `backend?/extra`, and only `b` 1.0.2 enables `bridge`'s optional `backend`. `bridge` has no edge into `a` or `b`, so decision 3 takes theirs' entry. The merge needs the package `extra`, which neither branch locked, while M1, rule F and R15 all pass. The same happens when theirs alone bumps `b`.

## Decision

This ADR amends ADR 0027 decision 3. ADR 0027 is not edited.

When a registry or git package that both branches hold, and that is not a dependent of the crate, differs between them in an edge other than into the crate, M1 applies only if the branch without the higher version changed nothing of its own: each of its registry and git packages, the lower version of the crate aside, is unchanged from base, or the branch with the higher version has it with the same checksum and dependencies (edges into the crate read as the higher version). Otherwise the refusal is R3.

Every registry and git package of the merged set is then as the branch with the higher version resolved it.

## Considered options

- Decision 3 as it is: accepts the example and writes a lockfile that lacks a package.
- Restore the comparison of all shared packages: safe, but undoes decision 3, which al-28 needs.
- Check on the index entries whether a weak feature can meet an activation: this is feature resolution. Rejected.
- Require that one resolution covers the merged registry packages (this decision).

## Consequences

- Narrows decision 3: a change of another package is accepted with M1 only when it comes from the branch with the higher version, or from both.
- Two crates bumped by both branches whose other packages differ are refused, as before ADR 0027.
- The agent corpus result of ADR 0027 is unchanged (21 of 32, no false merge).
- Merges in which M1 sees no such difference, and merges of one-sided changes without M1, are not affected. Weak features across branches there remain the open question of ADR 0025.

## References

- ADR 0025; ADR 0027; `docs/formats/cargo-lock.md` section 4.2.
- Fixture `tests/fixtures/rules/cargo/M1/refuse-weak-feature-met-across-branches`.
