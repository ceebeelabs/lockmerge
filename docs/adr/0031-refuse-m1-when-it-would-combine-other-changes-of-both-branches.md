# 0031. Refuse M1 when it would combine other changes of both branches (amends ADR 0027 decision 3)

- Status: Accepted
- Date: 2026-12-04

## Context

ADR 0027 decision 3 compares only the dependents of the crate and leaves every other package to the per-id rules. The earlier comparison of all shared packages also refused merges that take changes of both branches below packages other than dependents.

Such a combination is not safe in general. ADR 0030 shows that a feature request of one branch is resolved only against that branch's versions, so keeping it beside a version the other branch moved can write a wrong lockfile. The check ADR 0030 decides is not implemented, and nothing else in M1, rule F or R15 looks for this.

## Decision

This ADR amends ADR 0027 decision 3. ADR 0027 is not edited.

When a registry or git package that both branches hold, and that is not a dependent of the crate, differs between them in an edge other than into the crate, M1 applies only if the branch without the higher version changed nothing of its own: each of its registry and git packages, the lower version of the crate aside, is unchanged from base, or the branch with the higher version has it with the same checksum and dependencies (edges into the crate read as the higher version). It also withdraws nothing that the branch with the higher version keeps: no package of base that it removed is there, no dependency it removed from a path package is there, and the merged manifests have every dependency declaration of that branch. Otherwise the refusal is R3.

Removals count because the branch with the higher version resolved its packages with the removed request. For example, it keeps a `store` that locks an optional `codec` for a feature that only `server` requests, while the other branch removes `server`.

Every registry and git package of the merged set is then as the branch with the higher version resolved it, with every request it was resolved with.

## Considered options

- Decision 3 as it is: M1 then accepts combinations of the two resolutions that nothing checks.
- Restore the comparison of all shared packages: safe, but undoes decision 3, which al-28 needs.
- Check on the index entries which features the combination requests: this is feature resolution. Rejected.
- Require that one resolution covers the merged registry packages (this decision).

## Consequences

- Narrows decision 3: a change of another package is accepted with M1 only when it comes from the branch with the higher version, or from both.
- Two crates bumped by both branches whose other packages differ are refused, as before ADR 0027.
- The agent corpus result of ADR 0027 is unchanged (21 of 32, no false merge).
- Merges in which M1 sees no such difference, and merges of one-sided changes without M1, are not affected. ADR 0030 covers them once implemented.
- ADR 0029 accepts a retarget in M1. Under this decision it still does when the branch with the higher version made it (al-28), not when the other branch did. Whoever implements ADR 0029 meets this limit.
- Once ADR 0030 is implemented, this condition may be stricter than needed and can be revisited.
- The fixture is synthetic. It models a weak feature that adds no edge until the dependency is enabled; ADR 0030 reports that Cargo 1.96.0 activates weak features in the resolver, so Cargo is not expected to write these lockfiles. It tests the condition, not a state Cargo was seen to produce.

## References

- ADR 0027; ADR 0029; ADR 0030; `docs/formats/cargo-lock.md` section 4.2.
- Fixtures `refuse-weak-feature-met-across-branches` and `refuse-lower-side-withdraws-a-request` under `tests/fixtures/rules/cargo/M1/`.
