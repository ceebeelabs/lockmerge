# 0022. Cover case trees with one digest and count non-candidate skips (amends ADR 0007)

- Status: Accepted
- Date: 2026-11-30

## Context

ADR 0007 has `case.toml` record a SHA-256 of each file and `INDEX.toml` list
every considered merge with skip reasons. The bookkeeping counts against the
corpus size budget. In a first extraction of the real Cargo corpus (issue #109:
113 cases, 153 MB deduplicated) the per-file `case.toml` entries took 38.9 MB
and `INDEX.toml` 22.5 MB, about 60 MB together against a budget of 50 MB for the
whole corpus. #110 changed the form of both.

## Decision

- **Lockfiles.** `base`, `ours`, `theirs` and `expected` keep one `[sha256]`
  entry each in `case.toml`.
- **Trees.** `manifests/` and `index/` are each covered by one tree digest,
  `manifests_tree_sha256` and `index_tree_sha256` (the latter only for a case
  with an index). `check` recomputes them, so a changed, missing or extra file
  fails the gate.
- **Index provenance.** One `index_originals_sha256` covers the hashes of the
  whole registry cache files that the saved index files were reduced from.
  `check` cannot recompute it, since the originals are not saved.
- **Candidates.** `INDEX.toml` lists only candidate merges, the `[[merge]]`
  entries with `plain_git`: the cases, and the merges dropped by a quota, a
  choice rule or a later proof.
- **Other skips.** They are counts per repository and reason, in
  `[skipped.<repository>]` tables.
- **Older form.** `check` still verifies a tree file by file when its digest
  key is absent. When the extractor keeps another repository's older entries, a
  case or a quota or choice-rule skip stays listed even without `plain_git`.

The exact digest and table formats are in
[docs/02-oracle.md](../02-oracle.md), sections 6.1 and 6.2.

## Considered options

- Keep per-file hashes and list every merge: names each changed file and each
  skipped merge, but the bookkeeping alone exceeds the budget.
- Raise the budget: keeps the detail at the cost of repository growth.
- Tree digests and skip counts (chosen).

## Consequences

- A tree digest mismatch names the directory, not the file.
- `INDEX.toml` no longer says which merge was skipped for a reason that is only
  counted; finding it takes another scan of the history.
- The hash of a single original index file is no longer recorded.
- The saving has not been measured on a re-extracted corpus, so this does not
  show that the corpus now fits the budget.
- The rest of ADR 0007 stands.

## References

- [ADR 0007](0007-fixture-layout-and-extraction.md)
- [docs/02-oracle.md](../02-oracle.md), sections 6.1, 6.2 and 6.4
- Issues #109 and #111; pull request #110
