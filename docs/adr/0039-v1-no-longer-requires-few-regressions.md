# 0039. v1 no longer requires few regressions against plain git (amends ADR 0017)

- Status: Accepted
- Date: 2026-12-19

## Context

[ADR 0017](0017-v1-also-requires-few-regressions-against-plain-git.md) decision 1 blocks v1 until regressions are at most 5% of `git-clean-correct` cases on each Cargo corpus. The diagnosis in [05-git-clean-regressions](../05-git-clean-regressions.md) (#86, #140) found 23 regressions of 32 on the real corpus. With all five rules it proposed (ADRs 0033 to 0037) the best case is 19 of 32 (59%), measured with throwaway code looser than the proposed conditions. It proposes no rule for the other causes it lists, such as changed feature selections, where a mistake would write a wrong lockfile. Rules alone, as far as the diagnosis found, cannot bring the real corpus to 5%.

## Decision

The owner decided this on 2026-12-19.

1. v1 no longer requires regressions of at most 5% of `git-clean-correct` cases. This replaces ADR 0017 decision 1, and `check --release v1` no longer checks it.
2. Everything else in ADR 0017 stays, including the per-PR regression ratchet: `max_regressions` in `baseline.toml` is required, the gate fails above it, and it may only go down.
3. 5% remains the goal for a later release. Issue #150 measures a fallback to git's own merge as a possible route to it. This ADR does not decide on that fallback.

## Considered options

- Drop the v1 requirement and keep the ratchet (option A). Chosen: regressions cannot grow unnoticed, and v1 does not wait for a target the rules cannot reach.
- Fall back to git's own merge (option B): not decided. ADR 0003 rejected writing an unproven text merge; #150 measures it first.
- Keep the 5% requirement: blocks v1 with no known way to meet it.

## Consequences

v1 may ship refusing many merges that plain git completes correctly, so installing lockmerge can make some merges worse than plain git. The README says so. `check` still reports the regression count, so the number stays visible.

## References

- ADR 0005, ADR 0017, [02-oracle](../02-oracle.md) section 5.
- [05-git-clean-regressions](../05-git-clean-regressions.md); issues #86, #149, #150; pull request #140.
