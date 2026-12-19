# 0038. Run the L3 audit with `cargo metadata --locked`, and blame a merge only when both sides pass

- Status: Accepted
- Date: 2026-12-19

## Context

[02-oracle](../02-oracle.md) section 4 asks for a scheduled audit in which the real package manager checks what lockmerge wrote, and leaves the details to the audit's own design: the command, how targets are stubbed, and how a preparation failure is told from a lockfile failure. A false `resolved-wrong` sends someone after a bug that is not there, and a wrong merge filed as a preparation failure hides the one outcome the project cannot accept.

## Decision

1. **Command.** `lockmerge-bench audit` replays every case of the `cargo` and `cargo-agent` corpora and, for each `resolved-correct`, `resolved-unverified` or `resolved-waived` result, runs `cargo metadata --locked --format-version 1` in the lockfile's directory, without `--no-deps`. Both branch orders are checked when their bytes differ.
2. **Tree.** The merged manifests of the replay, the merged lockfile and, for each package, an empty file for: the library (`[lib] path`, else `src/lib.rs`); each declared binary, example, test and benchmark (its `path`, else the default of its name); and the build script when `build` names one or `links` requires one. `src/main.rs` is written for a package with neither a library nor a declared binary. A `default-run` binary that is not declared gets `src/main.rs` if it has the package's name, else `src/bin/<name>.rs`. A build script's content plays no part in resolution. The report lists the stubs. A manifest git left unmerged makes the case unaudited.
3. **What blames the lockfile.** Only a failure whose message is about the lockfile or the resolution from it: the `--locked` refusal, an unparseable lockfile, a checksum mismatch, a duplicated package, or a resolver error (no version selected, a dependency cycle, a `links` conflict). Every other failure is `audit-prep-failed`.
4. **Controls.** Such a failure is `resolved-wrong` only if Cargo accepts both `ours` and `theirs`, each with its own manifests and lockfile, prepared the same way. Otherwise it is `audit-prep-failed`, and the report shows both messages.
5. **Restore mode** (`--restore`). The tree is a checkout of `ours` from the original repository, plus the files only `theirs` added for the merged tree, with the merged lockfile and manifests written over it. The repository's `.cargo` directories and `rust-toolchain` files are removed, since they can choose the programs Cargo runs. A repository or commit that cannot be fetched falls back to stubs, and the report says so.
6. **Result.** The audit fails on any `resolved-wrong`, on a case it cannot replay, and on a run in which lockmerge wrote lockfiles and Cargo could judge none. It changes no baseline.

The wrong merges of ADR 0030, and a neighbor of each that merges, are audit cases in `crates/lockmerge-bench/tests/audit_adr0030.rs`. They run in the ordinary tests, with a directory source in place of crates.io.

## Considered options

- `cargo tree --locked`: also needs the resolve, but selects features and targets for one build and can fail for reasons of the host. `cargo metadata` reads the whole workspace. Chosen: `metadata`.
- `cargo generate-lockfile` or `cargo update` and compare: answers what Cargo would choose, not whether it accepts the file.
- Count every Cargo failure as wrong: a network error or a missing file would be a false alarm.
- No controls: a manifest the extractor did not save, or a setting the tree lacks, would read as a wrong merge.

## Consequences

- A repository whose committed lockfile is stale at a parent, or that current Cargo cannot read, is never judged. A wrong merge there stays hidden; the report lists the case so the owner sees it.
- A Cargo message not in the list makes a real failure look like a preparation failure. The list is extended when one is seen.
- The audit uses the Cargo of the directory it is run from (under rustup, that directory's toolchain), not the version that wrote the lockfiles. The report names it.
- The audit is not a required check.

## References

- [02-oracle](../02-oracle.md) sections 4 and 7; ADR 0005; ADR 0030.
- Issues #23 and #132.
