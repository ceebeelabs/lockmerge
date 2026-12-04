# 0029. Accept a one-sided retarget that no feature selection can affect (amends ADR 0008 decisions 3 and 4)

- Status: Proposed
- Date: 2026-12-04

## Context

In al-06, al-07, al-14 and al-28 of the agent corpus, one branch's `cargo add` also moved the `windows-sys` edge of `dirs-sys`, `errno`, `miow`, `rustix`, `tempfile` and `winapi-util` from 0.60.2 to 0.61.2. Both versions are locked in base, ours, theirs and `expected`, and the six packages do not change version. The other branch leaves the six entries as in base. `expected` takes the new edges in all four cases. The per-id rules refuse with R14, "the target changed without a version move of the crate".

The lockfiles do not determine one target. Both are states Cargo writes: in al-14 one branch's `cargo add` moved the edges and the other branch's `cargo add` kept them. What a rule can prove is that the retargeted file is a valid resolution that keeps the branch's change. Why Cargo moves the edges was not established.

The cases' index entries show that all six packages depend on `windows-sys` unconditionally (not optional), with a range that spans both versions, and that no `[features]` item of theirs names it. Neither `windows-sys` version has an optional dependency or a feature that forwards (`dep:` or `/`).

## Decision

A change of dependency targets of a registry package P, made by one branch S while the other branch O leaves P as in base, is accepted when all of these hold:

1. P has the same checksum in base, ours and theirs, and S changed only the targets of dependency names P already had. Each such name D has exactly one edge before and one after.
2. The old target T and the new target T' are registry versions of D from one source. Each is in base, ours and theirs with an identical entry, and both stay in the merged set.
3. P's index entry, matched by checksum, declares every dependency on D as not optional, and no `[features]` item names such a dependency in any form.
4. The index entries of T and of T', matched by checksum, have no optional dependency and no `[features]` item with `dep:` or `/`.

A missing or unreadable entry refuses with R14. Every other change of target keeps refusing.

The argument: S's lockfile was resolved with this P and this target, so P's requirement admits T' and T' has every feature P asks of it (the dependency is always active, so S asked). No feature of P forwards to D, so no request on P from either branch can ask more of T'. T and T' have the same dependencies under any selection of features, so moving P's requests between them changes no other edge.

M1 needs the same exception. It refuses shared registry packages that differ between ours and theirs in more than edges into the bumped crate. A difference that is a retarget accepted above, in a package with no edge into the bumped crate, does not count.

## Considered options

- Keep the refusal: safe, and it keeps two git-clean cases refused (al-06, al-07).
- Accept when the new target is in the merged set, P's index requirement admits it and O left P as base: this misses feature requests. A feature of P that forwards to D, or an optional dependency of T', could need an edge the merged file lacks. Rejected.
- Accept any retarget S made, because S's lockfile proves it: the same gap, for the features O asks for. Rejected.
- Require S's lockfile to be kept whole and O to add only closed additions (the conditions of ADR 0025): sound and needs no new index reading, but O moves a locked package in al-06, al-07 and al-28, so it resolves only al-14. Rejected as too narrow.
- Require that no feature selection can matter (this decision).

## Consequences

- Measured with a throwaway change that accepts every `windows-sys` retarget and makes the M1 exception (cruder than the conditions above, which were checked against the index entries with a script): al-07 and al-28 resolve equal to `expected`. The agent corpus goes from 19 to 20 of 32 reachable conflicts and from 2 to 1 git-clean regressions.
- al-06 stays refused: `log` 0.4.34 drops `serde`, which its index entry still lists (rule F).
- al-14 also needs ADR 0025, which is accepted and not implemented.
- A crate whose old or new target has any optional dependency stays refused.
- That Cargo keeps either admissible target under `--locked` is unverified by running Cargo on the merged files.
- The registry index cache is read in one more situation. A cold cache refuses.
- The rule is not implemented. The code needs a test of the accepted case and of each neighbor: an optional dependency on D, a feature of P naming D, an optional dependency of T or of T', an entry that differs between the inputs, and no index entry.
- It is one more input to the interaction condition of ADR 0030: the new edge is a request of S.

## References

- Issue #127; ADR 0008 decisions 3, 4 and 9; ADR 0017; ADR 0025.
- Cases al-06, al-07, al-14 and al-28 under `tests/fixtures/cargo-agent/alacritty-alacritty`.
