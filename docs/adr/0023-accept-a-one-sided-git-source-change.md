# 0023. Accept a one-sided git source change (amends ADR 0008 decision 7)

- Status: Accepted
- Date: 2026-12-01

## Context

ADR 0008 decision 7 and rule R12 of [cargo-lock.md](../formats/cargo-lock.md) refuse any source change for the same name and version, whichever branch made it. In the real Cargo corpus R12 is the cause of 21 of 64 reachable conflict refusals (issue #116), mostly bumps of a dependency taken from a git branch, made on one branch only. A change that only one branch made has the same shape as a one-sided version bump, which lockmerge already takes when rules B1, C and F prove it.

## Decision

This ADR amends rule R12 (ADR 0008 decision 7) for one case. ADR 0008 is not edited.

1. **A source change on one branch only is a one-sided move.** It applies to a non-path entry: base has it at one source, one branch (the moving branch) replaces that id by an id of the same name and version at another source, also not a path, and the other branch keeps base's. The old and the new id must be an unambiguous pair; anything else refuses as before.
2. **All of these must hold.** If any does not, or cannot be checked, the merge is refused.
   - The other branch's entry for the old id is byte-identical to base's.
   - No entry of the other branch gains an edge into the old or the new id.
   - The merged manifest declares the new source. A source that no merged manifest declaration shows is not proven.
   - The proofs of rules B1, C and F pass as for a version bump.
3. **What stays refused.** A source change made on both branches is refused. So are disjoint sources added on both sides (R15); a name and version that the two branches add at different sources is not a move of an entry of base and stays under R12.

No other rule changes. In particular, the move of a git crate to another version stays refused (ADR 0018 decision 4).

## Considered options

- Keep R12 as it is: simple and safe, but it keeps refusing the 21 reachable conflicts of the real corpus that it causes today.
- Accept a one-sided source change on the lockfiles alone: nothing would show that the merged manifests ask for the new source, or that the other branch does not need the old one.
- Accept it under the conditions above (this decision).
- Also combine source changes made on both branches: neither branch's resolution covers the combination; refused.

## Consequences

- Some merges that R12 refuses today can be accepted. How many of the 21 is not known: each one still has to pass the later rules.
- The new id is one that only one branch added, so R15 still applies to it: when its trigger holds, a git id that only one branch holds is refused.
- The `[patch]` condition of ADR 0018 decision 2 still applies: a source changed through a `[patch]` table that only one branch changed stays refused (R14).
- The manifest rules must learn to prove a declaration of a git source; today B1 reads registry and path declarations only. Without manifests the change is refused.
- The code change needs, for each condition, a test of the case it accepts and of the neighboring case it refuses. Until this ADR is accepted and implemented, R12 refuses as before.

## References

- Issues #114 (the proposal) and #116.
- ADR 0008 decision 7; ADR 0018; `docs/formats/cargo-lock.md` sections 4.2 and 4.4.
