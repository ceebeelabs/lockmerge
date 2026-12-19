# Architecture decision records

lockmerge records its significant decisions as architecture decision records
(ADRs). Each research document in `docs/` ends in the ADRs for the decisions it
makes, and the owner accepts or rejects them.

An ADR is a short note on one significant decision: context, decision,
considered options and consequences. Write one when a decision is hard to
reverse, shapes more than one format or crate, or is one a reviewer would
reasonably ask "why?" about. The ADR goes in the same pull request that makes
the decision.

## Files

- One file per decision, named `NNNN-short-title.md`, numbered in the order
  decided. Use the next free number.
- Start from [template.md](template.md).
- Titles never carry a status.

## Status

Status is one of `Proposed`, `Accepted`, `Rejected`, `Deprecated`, or
`Superseded by [NNNN](NNNN-title.md)`. Date is the date of the last status
change (YYYY-MM-DD).

## Who decides

- Authors only ever write `Proposed`, and only in an open pull request.
- The owner accepts, rejects or asks for a revision before that pull request
  merges. The status and date are then updated in the same pull request, so
  nothing merges as `Proposed`.
- Rejected ADRs are kept.
- An accepted ADR is not rewritten, except for its status, date and
  superseding link. A changed decision is a new ADR that supersedes the old
  one.

## Index

| ADR | Decision | Status |
| --- | --- | --- |
| [0001](0001-record-architecture-decisions.md) | Record architecture decisions as ADRs in `docs/adr/` | Accepted |
| [0002](0002-scope-of-lockmerge-v1.md) | Scope of lockmerge v1: narrow (Cargo.lock, uv.lock, pnpm-lock.yaml) | Accepted |
| [0003](0003-merge-driver-contract.md) | The merge driver contract: inputs, exit codes, markers on refusal, manifests from git objects | Accepted |
| [0004](0004-server-side-merge-fallback.md) | Server-side merge fallback: detection with `lockmerge check` in CI | Accepted |
| [0005](0005-what-the-benchmark-counts-as-correct.md) | What the benchmark counts as correct | Accepted |
| [0006](0006-false-merge-gate-in-ci.md) | False-merge gate in CI | Accepted |
| [0007](0007-fixture-layout-and-extraction.md) | Fixture layout and extraction | Accepted |
| [0008](0008-safe-merge-and-refusal-rules-for-cargo-lock.md) | Safe-merge and refusal rules for Cargo.lock | Accepted |
| [0009](0009-opt-in-cargo-validation-mode.md) | Opt-in cargo validation mode (not v1) | Accepted |
| [0010](0010-how-the-driver-finds-the-commits.md) | How the driver finds the commits (amends ADR 0003) | Accepted |
| [0011](0011-crate-layout.md) | Crate layout | Accepted |
| [0012](0012-format-trait-and-merge-result-type.md) | Format trait and the merge result type | Accepted |
| [0013](0013-refusal-and-reporting-model.md) | Refusal and reporting model | Accepted |
| [0014](0014-parsers-are-read-only.md) | Parsers are read-only; `toml_edit` for TOML | Accepted |
| [0015](0015-r15-is-a-whole-file-refusal.md) | R15 is a whole-file refusal (corrects the context of ADR 0013) | Accepted |
| [0016](0016-how-the-cargo-manifest-rules-read-and-compare-manifests.md) | How the Cargo manifest rules read and compare manifests | Accepted |
| [0017](0017-v1-also-requires-few-regressions-against-plain-git.md) | v1 also requires few regressions against plain git (amends ADR 0005) | Accepted |
| [0018](0018-read-patch-exactly-and-accept-one-sided-path-crate-version-moves.md) | Read `[patch]` exactly and accept one-sided path-crate version moves (amends ADR 0016) | Accepted |
| [0019](0019-a-manifest-conflict-of-two-insertions-is-read-as-both.md) | A manifest conflict of two insertions is read as both (amends ADR 0008 decision 10 and ADR 0010) | Accepted |
| [0020](0020-read-links-only-for-ids-one-side-added-and-relax-identical-entries-in-c-and-m1.md) | Read `links` only for ids one side added, and use the identical-entry relaxation in C and M1 e (amends ADR 0008 decision 15 and ADR 0016 decision 3) | Accepted |
| [0021](0021-take-merge-commits-from-merged-pull-request-branches-as-cases.md) | Take merge commits from merged pull request branches as cases (amends ADR 0005 and ADR 0007) | Accepted |
| [0022](0022-cover-case-trees-with-one-digest-and-count-non-candidate-skips.md) | Cover case trees with one digest and count non-candidate skips (amends ADR 0007) | Accepted |
| [0023](0023-accept-a-one-sided-git-source-change.md) | Accept a one-sided git source change (amends ADR 0008 decision 7) | Accepted |
| [0024](0024-accept-a-dropped-dependency-the-index-never-lists.md) | Accept a dropped dependency the index never lists (amends ADR 0008 rule F) | Accepted |
| [0025](0025-accept-a-new-declaration-when-the-other-branch-only-adds-inert-requests.md) | Accept a new declaration of a locked crate when the other branch only adds what cannot interact (amends ADR 0016 decision 3 and ADR 0020 decision 2) | Accepted |
| [0026](0026-keep-the-higher-of-two-compatible-versions-the-branches-add.md) | Keep the higher of two compatible versions the branches add (amends ADR 0008 decisions 4 and 8) | Accepted |
| [0027](0027-let-m1-accept-a-dependency-the-higher-version-never-lists.md) | Let M1 accept a dependency the higher version cannot have, and compare only its dependents (amends ADR 0008 decision 4 and ADR 0024) | Accepted |
| [0028](0028-keep-refusing-two-different-declarations-of-one-dependency.md) | Keep refusing two different declarations of one dependency (confirms ADR 0008 decision 5 and ADR 0019) | Accepted |
| [0029](0029-accept-a-retarget-that-no-feature-selection-can-affect.md) | Accept a one-sided retarget that no feature selection can affect (amends ADR 0008 decisions 3 and 4) | Accepted |
| [0030](0030-refuse-when-one-branchs-requests-meet-what-the-other-changed.md) | Refuse when one branch's feature requests meet what the other changed (amends ADR 0008 decision 4, ADR 0016 decision 3 and ADR 0020 decision 2) | Accepted |
| [0031](0031-refuse-m1-when-it-would-combine-other-changes-of-both-branches.md) | Refuse M1 when it would combine other changes of both branches (amends ADR 0027 decision 3) | Accepted |
| [0032](0032-count-withdrawn-manifest-entries-as-withdrawn-requests.md) | Count removed and changed manifest entries as withdrawn requests (amends ADR 0030 decision 2) | Accepted |
| [0033](0033-read-an-inherited-default-features.md) | Read an inherited `default-features` (amends ADR 0016 decision 3) | Accepted |
| [0034](0034-let-manifests-give-a-path-packages-links.md) | Let the merged manifests give a path package's `links` (amends ADR 0020) | Accepted |
| [0035](0035-leave-dev-edges-out-of-the-cycle-check.md) | Leave dev-dependency edges out of the cycle check (amends ADR 0016 decision 3) | Accepted |
| [0036](0036-read-patch-and-repeated-declarations-in-m2.md) | Read `[patch]` and repeated declarations in M2 (amends ADR 0008 decision 5 and ADR 0018) | Accepted |
| [0037](0037-accept-a-new-workspace-crate-that-cannot-interact.md) | Accept a new workspace crate that cannot interact (amends ADR 0010 decision 4 and ADR 0016 decision 3) | Accepted |
| [0038](0038-run-the-l3-audit-with-cargo-metadata-and-two-controls.md) | Run the L3 audit with `cargo metadata --locked`, and blame a merge only when both sides pass | Accepted |
| [0039](0039-v1-no-longer-requires-few-regressions.md) | v1 no longer requires few regressions against plain git; the per-PR ratchet stays (amends ADR 0017) | Accepted |
