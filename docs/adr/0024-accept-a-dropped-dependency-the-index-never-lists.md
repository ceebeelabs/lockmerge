# 0024. Accept a dropped dependency the index never lists (amends ADR 0008 rule F)

- Status: Proposed
- Date: 2026-12-01

## Context

Rule F (ADR 0008 decision 4; section 4.2 of [cargo-lock.md](../formats/cargo-lock.md)) refuses a version change whose new entry lacks a dependency name that another version of the crate has. Features decide which optional dependencies a crate has in the lockfile, and registry manifests are not in git, so a missing name may mean a feature that the other branch still needs. The rule therefore also refuses bumps where the new release no longer has the dependency at all; that cost was accepted. In the real Cargo corpus this is the cause of 18 of the 30 refusals with code FEATURES (issue #116).

The registry index entry of a version lists the dependencies it declares. lockmerge already reads entries from Cargo's local registry index cache, matched by name, version and checksum, for the native-links proof (ADR 0008 decision 15; [cargo-registry-index.md](../formats/cargo-registry-index.md)), and the benchmark saves them with its cases (ADR 0022).

## Decision

This ADR amends rule F. ADR 0008 is not edited.

1. **What F accepts.** In a one-sided version bump of a registry crate, F accepts a new version that lacks a dependency name of the old version only when the new version's index entry has no dependency with that name in any form: optional, target-specific or for any feature. Every missing name must pass.
2. **The entry.** It is read from the local registry index cache, read-only and offline, and counts only if its name, version and checksum equal the lockfile's, as for the links proof. A dependency has the name if either its `name` or, for a renamed dependency, its `package` equals it; its kind does not matter. If several index directories have a matching record, none may list the name.
3. **Refusal.** F refuses, as before, when the entry is missing (no cache, no file, no record with that version and checksum), when it is unreadable (the file, the record or its list of dependencies is not read exactly), or when it still lists the name.

Everything else about F and the other rules is unchanged. The other branch must still have left the old entry as in base. M1, which requires the higher version to keep every dependency name, and a registry package that loses a dependency without a version change are not affected.

## Considered options

- Keep rule F as it is: needs no further input, but keeps refusing bumps that drop a dependency for good.
- Read the entry's features and optional flags and decide which dependencies the merged features would enable: this needs Cargo's feature resolution; a mistake would write a wrong lockfile.
- Accept only a name the new version's entry does not list at all (this decision): needs no feature resolution.

## Consequences

- Some bumps refused today can be accepted when the cache has the new version's entry. A cold or absent cache refuses them as today, so the result depends on the cache, but a missing cache only causes refusals.
- The registry index cache is read in one more situation than the trigger of R15 (ADR 0008 decision 15).
- The index reader must read the dependencies of a record, which it does not do today. The format document must pin the fields it reads before code reads them.
- The code change needs a test of the accepted case and of each neighbor it refuses: an entry that is missing, one that is unreadable, and one that still lists the name (as optional, target-specific, renamed or for a feature). Until this ADR is accepted and implemented, rule F refuses as before.

## References

- Issues #115 (the proposal) and #116.
- ADR 0008 decisions 4 and 15; ADR 0022; `docs/formats/cargo-lock.md` sections 4.2 and 4.5; `docs/formats/cargo-registry-index.md`.
