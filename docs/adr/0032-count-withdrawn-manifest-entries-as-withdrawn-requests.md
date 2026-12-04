# 0032. Count removed and changed manifest entries as withdrawn requests (amends ADR 0030 decision 2)

- Status: Accepted
- Date: 2026-12-04

## Context

Condition 2 of ADR 0030 starts from what the lockfiles show a branch stopped asking for: ids it lacks and targets it removed. A path manifest can withdraw a request without either. A dependency declared twice loses one declaration, or a `[features]` entry is removed, while every lockfile edge of that branch stays. The other branch can then keep an optional dependency that nothing requests.

## Decision

Condition 2 also starts from the base targets of every declaration or `[features]` entry that a branch removed from a path manifest, or changed other than in the version requirement, and of every dependency of a path package that left the workspace. As for condition 1, a manifest that is needed and cannot be read refuses the merge.

## Considered options

- Condition 2 as written: a withdrawn request that only a manifest shows is not checked.
- Rely on rule C: it allows the other branch to remove a declaration.
- Add the manifest starting points (this decision).

## Consequences

- More merges are refused. The benchmark result is the same as without the check.
- The case was found by reading the rules; Cargo was not run on it.

## References

- ADR 0030; ADR 0016 decision 3; issue #130.
