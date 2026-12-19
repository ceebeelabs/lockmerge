# Cargo.lock

Charter section C, first format. This document is the model for the other
formats. Its decisions are recorded in [ADR 0008](../adr/0008-safe-merge-and-refusal-rules-for-cargo-lock.md),
[ADR 0009](../adr/0009-opt-in-cargo-validation-mode.md) and
[ADR 0010](../adr/0010-how-the-driver-finds-the-commits.md), all Proposed.

Sources were checked on 2026-11-20. Cargo is MIT OR Apache-2.0. Claims about
runtime behavior that nobody has run are marked **unverified**. Claims about the
Cargo and Git sources come from a summarizing read, so they name functions, not
line numbers.

## 1. Source of truth

Cargo's parser and serializer, in rust-lang/cargo (paths current on `master`;
line links need a second pass):

- Version enum and defaults: [`src/resolver/resolve.rs`](https://github.com/rust-lang/cargo/blob/master/src/resolver/resolve.rs) (enum about lines 72 to 101, `with_rust_version` about 125 to 151; approximate).
- Decoding, edge lookup, `[metadata]`: [`src/resolver/encode.rs`](https://github.com/rust-lang/cargo/blob/master/src/resolver/encode.rs), functions `into_resolve`, `encodable_package_id`, `encodable_source_id`, `impl Serialize for Resolve`.
- Schema structs: [`crates/cargo-util-schemas/src/lockfile.rs`](https://github.com/rust-lang/cargo/blob/master/crates/cargo-util-schemas/src/lockfile.rs) (`TomlLockfile`, `TomlLockfileDependency`, `TomlLockfilePackageId`).
- Text writer, header, trimming, no rewrite if equal: [`src/ops/lockfile.rs`](https://github.com/rust-lang/cargo/blob/master/src/ops/lockfile.rs) (`serialize_resolve`, `are_equal_lockfiles`, `write_pkg_lockfile`).

Prose: [FAQ](https://doc.rust-lang.org/cargo/faq.html), [resolver](https://doc.rust-lang.org/cargo/reference/resolver.html), [`cargo metadata`](https://doc.rust-lang.org/cargo/commands/cargo-metadata.html), [specifying dependencies](https://doc.rust-lang.org/cargo/reference/specifying-dependencies.html), [workspaces](https://doc.rust-lang.org/cargo/reference/workspaces.html).

## 2. Lockfile versions

| Version | Introduced | Recognized by | lockmerge |
| --- | --- | --- | --- |
| V1 | baseline | no `version` key; checksums in `[metadata]` as `"checksum <id>"` | Refuse |
| V2 | 1.38 ([#7070](https://github.com/rust-lang/cargo/pull/7070), merged 2019-07-23); default 1.41 to 1.52 | no `version` key; per-package `checksum`; edges may omit version or source | Refuse |
| V3 | 1.47; default 1.53 to 1.82 | `version = 3` | Support |
| V4 | 1.78 (#12852); default from 1.83 | `version = 4` | Support |
| V5 | unstable, needs `-Znext-lockfile-bump` | `version = 5` | Refuse |

Decoder: `Some(4) => V4`, `Some(5)` only when nightly features are allowed,
`None => V1`. V2 is inferred when an edge omits version or source
(`version.max(V2)` in `lookup_id`). V1 and V2 cannot be told apart by a header,
so both are refused. `max_stable()` is V4. V3 and V4 differ in one way: V4
writes the URL-encoded source (`as_encoded_url`), V3 the plain URL.

Cargo upgrades the version when it rewrites a file whose version is below the
default for the workspace's rust-version, and refuses versions above
`max_stable` without the flag (`write_pkg_lockfile`; **unverified by running
Cargo**). **Rule:** base, ours and theirs must declare the same version;
otherwise refuse.

## 3. Data model

Top-level fields in schema order: `version`, `package`, `root`, `metadata`,
`patch`.

- `[[package]]` fields in order: `name`, `version`, `source`, `checksum`, `dependencies`, `replace`. Only `name` and `version` are always present.
- `source` is absent for path packages (workspace members and path dependencies) (`encodable_source_id` returns `None`). Otherwise `registry+...`, `sparse+...` or `git+...#<commit>`.
- `checksum` appears for registry packages only.
- `dependencies` is a list of strings, absent when empty.
- **Edge format** (`TomlLockfilePackageId`): `name`, optional ` version`, optional ` (source)`. The writer (`encodable_package_id`) drops the source when only one source exists for that name and version in the file, and drops the version when only one version of the name exists in the file. **The textual form of an edge depends on every other package in the file.**
- Reading: `lookup_id` returns `None` silently when a version-less edge matches several versions, or a source-less edge matches several candidates. Cargo then ignores the edge.
- Duplicate (name, version, source) is a hard error.
- Workspace members are path packages and the roots of the graph. Stale path packages are skipped on read.
- Edges are by **package name** (the real crate name), not by the rename key a manifest may use (`foo = { package = "bar" }`).
- `[metadata]` holds only V1 checksums in practice; on V2 and later a `checksum` key in it makes Cargo drop all checksums. `[root]` is V1 only. `replace` is old-style `[replace]`.
- `[[patch.unused]]`: patches that matched nothing; package fields, no dependencies.
- The lockfile records every edge for all features and targets of workspace members (dev, build, optional, target-specific). **Unverified by running Cargo.** Rule M2 relies on this only in the safe direction: if it is wrong, the edge set and the manifest set will not match and M2 refuses.

## 4. What a provably safe merge is

### 4.1 Method

1. Parse base, ours and theirs with a parser that keeps text spans. All three must be v3 or v4 with the same version.
2. Resolve every edge in each file to a full id using Cargo's lookup rules, per file. Ambiguous or unresolved edge: refuse.
3. A package is `{id, checksum, set of resolved edges}`. Compare in this form, never as text.
4. Merge three-way per id (4.2), then apply M1 to M3 where their conditions hold.
5. Validate the merged set (4.3).
6. Re-emit canonical text (section 5), keeping original bytes for entries whose canonical form did not change.

**Invariant for the zero-wrong-merge gate:** the merged id set is a subset of
the union of the three id sets, every checksum is copied from an input, and
every edge in the output either exists in an input (re-pointed only by M1) or
is proven against the merged manifest (M2).

### 4.2 Rules

Per-id base rules (lockfile only):

| Case | Result |
| --- | --- |
| Same in ours and theirs (including both added the same) | take it |
| Changed on one side only | take the changed one |
| Added on one side only | take it |
| Removed on one side, unchanged on the other | remove, then validate |
| Both added the same id with different checksum or edges | refuse |
| Both changed the same id differently | refuse unless M1 or M2 applies |
| Removed on one side, changed on the other | refuse unless M3 applies |

**F. Dependency carry for version changes (lockfile only).** Features decide
which optional dependencies a crate has in the lockfile, features reach a crate
through other crates (`app` enables `rand/getrandom`, which forwards to
`rand_core/getrandom`), and registry manifests are not in git. So whenever the
merged set takes a different version of a crate than at least one input has
(M1, B1, or the base rules choosing between differing entries of one crate
name), the chosen entry's set of dependency names must contain the union of the
dependency names of that crate's entries in base, ours and theirs. If any is
missing: refuse, except as follows ([ADR 0024](../adr/0024-accept-a-dropped-dependency-the-index-never-lists.md),
amended by [ADR 0027](../adr/0027-let-m1-accept-a-dependency-the-higher-version-never-lists.md)).
In a one-sided version bump of a registry crate, the new version may lack a
dependency name of the old one, and in M1 the higher version H may lack a
dependency name of base's or the lower version's entry, only when the index
entry of the new version or of H (4.5, "Registry index cache") has no dependency
of that name that could produce an edge: no normal or build dependency in any
form (optional, target-specific, also a target that never matches, renamed, or
for any feature), by `name` or `package`. Development dependencies are ignored,
since Cargo does not propagate those of a dependency. Every missing name must
pass. F refuses when the entry is missing or unreadable (a `kind` it does not
know included), or when it still lists the name. M1's other conditions are
unchanged. The exception does not apply to a path or git package, to a source
change (R12), or to a package that loses a dependency without a version change.
F needs no manifest, so it applies in the fallback too. It still refuses some
legitimate bumps that drop a dependency; that cost is accepted.
Accept: rand_core 0.6.2 (base), 0.6.3 (ours), 0.6.4 (theirs), all with the same
dependency names. Refuse: ours has `getrandom` on rand_core 0.6.3 (feature
enabled), theirs' 0.6.4 has none; this holds with no manifests, with ours not
bumping rand_core (0.6.2 gaining `getrandom`), and with the feature requested
through a changed indirect dependent (`wrapper` 1.1.0 on ours newly enabling
`rand/getrandom`).
Accept: ours bumps fastrand 1.8.0 to 2.0.0, which drops `instant`, and the
entry of 2.0.0 lists no `instant`, or lists it only as a development
dependency. Refuse: the same with an entry that lists `instant` (as an optional,
say, or as a build dependency), or with no readable entry.
Accept (M1): `log` 0.4.28 (base) depends on `serde`, ours moves to 0.4.34 and
theirs to 0.4.30, both on `serde_core`; the entry of 0.4.34 names `serde` only
as a development dependency. Refuse: the same with an entry of 0.4.34 that lists
`serde` as an optional dependency.
A manifest-only feature change that the lockfile does not
show on one side is caught by M1 condition e where manifests exist, and in the
fallback by refusing M1 whenever a path package exists.

*What "equal" means in C(i) and M1 e* (as implemented). The `[features]`
tables, the workspace `members` and `exclude`, the resolver and the edition are equal, and so is every dependency
declaration of the root manifest and of every path package, compared without
its version requirement (that is B1's and M1 a's business): `package`, source,
`features`, `default-features`, `optional`, after `workspace = true`
inheritance. Two differences, which only the other branch can have made, are
allowed: a declaration the side lacks that selects nothing (no `features`,
default features, not optional), is a registry dependency and names a crate
the side's lockfile does not contain (the format document's own B1 accept case
adds such a dependency to another member); and a declaration the side has,
equal to base's, that the merged manifest lacks (the other branch removed it,
which only withdraws a request).

**D. No downgrades.** A registry, git or path crate whose chosen version is lower than
its version in base is refused. A lower version can lack a feature the merged
manifest enables on the other side (base rand 0.8.4 with `min_const_gen` enabled
by ours, theirs alone downgrading to 0.8.3, which lacks it), and the lockfile
and the registry metadata cannot prove otherwise. Upgrades within a semver
class are assumed to keep features, which is **unverified**; M1 also requires H
to be higher than base's version.
Accept: neither side changes a feature declaration, theirs bumps 0.8.4 to 0.8.5. Refuse: ours enables a feature and
theirs downgrades to 0.8.3.

**C. Feature coverage for every version change, across compatibility classes
too.** A version change taken from side S, whether one-sided or not and whether
inside a compatibility class or across one (rand 0.8.4 to 0.9), is taken only if
(i) for every path package, the declarations of every registry and git
dependency and every `[features]` entry naming an external crate in the merged
manifest equal those of S's manifest of that package (M1 condition e), and
(ii) every registry or git package with an edge into the changed crate exists
with the same id in S (M1 condition b), because its feature requests were
resolved there. If manifests are unavailable and any path package exists, or S's
manifest cannot be read: refuse. The check reaches indirect dependents because
(i) covers every path package's declarations, not only those naming the crate.
Cross-class feature selection: a version change of a registry or git crate
across semver compatibility classes (rand 0.8.x to 0.9.x) is refused if the
other side changed any feature selection in any path manifest between base and
that side: any `[features]` table entry, or any dependency's `features`,
`default-features` or `optional` key, in any path package (member or nonmember
path crate, at any depth of path dependencies). It is also refused when the
manifests needed to check this are unavailable (fallback mode with a path
package present). Forwarding chains, direct or through registry crates, are not
proven. Accept: theirs upgrades rand 0.8.5 to 0.9.0 and ours changed no feature
selection. Refuse: wrapper has `legacy = ["rand/min_const_gen"]`, ours enables
`legacy`, theirs upgrades rand 0.8 to 0.9 (direct forwarding); and wrapper has
`legacy = ["bridge/legacy"]` where registry `bridge` forwards `rand/min_const_gen`,
ours enables `legacy`, theirs moves rand 0.8.5 to 0.9.0 (bridge case).
Accept: base rand 0.8.4 with `default-features = false`; neither side changes
features; theirs upgrades to 0.9 and its lockfile has every dependent. Refuse:
ours enables `min_const_gen` and theirs alone upgrades to 0.9, which lacks the
feature: the merged manifest differs from theirs in rand's features. Refuse
also when manifests are unavailable.

**B1. Manifest agreement for version changes.** A one-sided change that moves a
crate present in base to another version (a bump or downgrade, with the other
side leaving it alone) is taken only if, for every path package with an edge into
that crate, the merged manifest (4.5) declares a requirement the new version
satisfies. If no path package has an edge into it, B1 holds trivially. If a
path package has such an edge and manifests are unavailable: refuse (R14). The
other side may have changed a manifest only, which the lockfile does not show.
Pure additions and removals are not affected.
A one-sided move of a **path** package (a branch lacks base's id and has one new
id of the same name) is taken under B1 as well, with D, F and C ([ADR 0018](../adr/0018-read-patch-exactly-and-accept-one-sided-path-crate-version-moves.md)):
the merged manifest of the package declares exactly the new version (after
`version.workspace = true`) and none declares the old one; the other branch left
the entry as in base; the new entry keeps every dependency name; and every path
package with an edge into it declares it as a path dependency at its directory,
with a `version` requirement, if any, that the new version satisfies. A move of a
**git** crate is refused (R14): its version comes from another repository.
Accept: ours bumps serde 1.0.100 to 1.0.101; theirs adds `anyhow` to another
member; `app` still says `serde = "1"`. Refuse: same, but theirs pins `app` to
`serde = "=1.0.100"` (manifest-only change): 1.0.101 fails the requirement.

"Changed" uses the resolved comparison, so a changed edge target counts even
when the edge text is identical (the bare `"serde"` case).

**Retarget no feature selection can affect ([ADR 0029](../adr/0029-accept-a-retarget-that-no-feature-selection-can-affect.md)).**
A change of a package's dependency target that is not the version move of a
crate (the edge moves between versions that stay locked) is refused (R14),
except as follows. One branch S changed the targets of a registry package P and
the other branch leaves P as in base. It is accepted when all of these hold:

1. P has the same checksum in base, ours and theirs, and S changed only the
   targets of dependency names P already had. Each name D so changed has
   exactly one edge before and one after.
2. The old target T and the new target T' are registry versions of D from one
   source. Each is in base, ours and theirs with an identical entry (checksum
   and dependencies), and both are in the merged set.
3. P's index entry, matched by name, version and checksum, lists D, declares
   every dependency on D as not optional, and no `[features]` item of P names
   such a dependency: `x`, `dep:x`, `x/f` or `x?/f`, where `x` is D or a name D
   is renamed to.
4. The index entries of T and of T', matched the same way, have no optional
   dependency and no `[features]` item with `dep:` or `/`.

A missing or unreadable entry, or no index cache, refuses with R14. The index
fields read are `name`, `vers`, `cksum`, `v`, `links`, `features`, `features2`
and `deps`, and of each element of `deps`: `name`, `package`, `kind`, `req`,
`features`, `default_features`, `optional`, `target` and `registry`
([cargo-registry-index.md](cargo-registry-index.md), section 1). The rule
needs `name`, `package`, `kind` and `optional` of a dependency and the two
feature tables; the others are read because a record is read as for M5, and one
that is not in its required form is unreadable. Development dependencies are
ignored. Names are compared without regard to letter case or to `-` against
`_`. The new edge is a request of S for the check of ADR 0030, and the old one
a request S stopped making. A path or git package P is not covered.

In M1, a retarget accepted here, in a package with no edge into the bumped
crate, is taken when the branch with the higher version made it. It is still a
difference between the branches, so the condition "no combination of
resolutions" below applies to it ([ADR 0031](../adr/0031-refuse-m1-when-it-would-combine-other-changes-of-both-branches.md)):
a retarget by the branch without the higher version is refused (R3), and so is
one beside changes of that branch's own.

Accept: `client` moves from `store` 1.0.0 to 2.0.0, both locked for other
packages, and no entry has an optional dependency on `store` or a forwarding
feature. Refuse: `client`'s dependency on `store` is optional, a feature of
`client` names it, `store` 1.0.0 or 2.0.0 has an optional dependency or a
`dep:` or `/` item, one of them differs between the inputs, or an entry is
missing.

**M1. Both sides bumped the same registry crate to semver-compatible versions.**

Applies when, for a crate class K (same name, same registry source, same
compatibility class: same major, or same `0.minor`, or same `0.0.patch`), each
of ours and theirs has exactly one version in K, they differ (O and T), both
differ from base's, and neither is a prerelease. H is the higher of O and T,
taken from side S_H; L is the other. Accept only if **all** hold:

- a. For every path package in the merged set with an edge into K: its manifest (section 4.5) declares a dependency on that crate whose requirement H satisfies (semver requirement check with the `semver` crate, which Cargo itself uses). If any such path package exists and manifests are unavailable: refuse.
- b. Every non-path package in the merged set with an edge into K is present in S_H with the same id and checksum, with its K edge pointing at H there. This proves its own requirement admits H, because the same id and checksum means the same crate manifest. A registry or git package that exists only on the L side: refuse (its requirement is not in git and not provable).
- c. The merged set keeps only H in K. Edges into L or H are written as edges to H. H's entry and its edges come from S_H, and every edge must resolve in the merged set (V2). If H's edges name something that is itself a both-sides-bumped crate, M1 applies to it too; any unresolved chain: refuse.
- d. Checksum, source and version of H are copied unchanged from S_H.
- The dependents the branches share. Every registry or git package that has an edge into a version of the crate in ours or theirs, and that both hold, differs between them in nothing but its edges into the crate, so taking H's side's entry loses nothing. Any other package is not compared here: the per-id rules accept or refuse its change as they do without M1 ([ADR 0027](../adr/0027-let-m1-accept-a-dependency-the-higher-version-never-lists.md)), within the next condition.
- No combination of resolutions. If a registry or git package that both branches hold, and that is not such a dependent, differs between them in an edge other than into the crate, then every registry and git package of the side without H (L's own entry aside) is either unchanged from base or the same in S_H (checksum and dependencies, edges into the crate read as H). The side without H also withdraws nothing that S_H keeps: no package of base that it removed is in S_H, no dependency it removed from a path package is in S_H's entry, and the merged manifests have every dependency declaration that S_H's manifests have. Otherwise a feature request of one branch could be kept beside a version that only the other resolved ([ADR 0030](../adr/0030-refuse-when-one-branchs-requests-meet-what-the-other-changed.md), [ADR 0031](../adr/0031-refuse-m1-when-it-would-combine-other-changes-of-both-branches.md)).
- F. H keeps every dependency name of the entries of base, O and T, except one that H's index entry cannot produce (rule F above).
- e. Features. H's edges from S_H cover only the features S_H's graph was resolved with, and features reach K indirectly (an app enabling a feature of `rand` that forwards to `rand_core/getrandom`). So the check is not limited to dependents of K: for **every** path package in the merged set, the declarations of every registry and git dependency in the merged manifest (`features`, `default-features`, `optional`, `workspace = true` inheritance) and every `[features]` entry naming an external crate (`C/feat`, `C?/feat`, `dep:C`) must equal the same in the S_H side's manifest of that package. Any difference, or an S_H manifest that cannot be read: refuse. This proves S_H's lockfile was resolved with the merged feature set. Without manifests, M1 refuses whenever any path package exists (fallback, 4.6), and F applies in every case.

The registry requirements of other crates are not in git, so M1 proves them by
identity (condition b), not by reading them. The merged manifests are used only
for path packages (condition a).

Accept case: base serde 1.0.100; ours 1.0.101; theirs 1.0.102; every dependent
exists in theirs with an edge to 1.0.102 and the member manifest says
`serde = "1"`. Merge keeps 1.0.102.
A package without an edge into the crate that the branches changed differently
does not make M1 refuse: theirs, which has H, also bumps another crate that only
that package depends on, and the merge keeps its new edge. Neighbor refuse
cases: ours, which has L, makes that bump instead; a dependent of the crate also
depends on that other crate (it differs in more than the crate); the package
without an edge is changed by both branches differently (the combination
condition), or moved by the branch with H onto a
version that was already locked (R14, unless the retarget conditions above
hold). Also: ours enables `features = ["derive"]` on serde in the
member manifest (adding `serde_derive` to ours) and theirs bumps to the higher
1.0.102 without it: the merged manifest enables derive but S_H's graph has no
`serde_derive` (condition e), so M1 refuses and M3 must not prune it. The
indirect case: `app` depends on rand 0.8.5 with `default-features = false`;
ours enables rand's `getrandom` feature and bumps rand_core 0.6.2 to 0.6.3,
theirs bumps rand_core to 0.6.4 without the feature: the merged manifest differs
from S_H's in rand's features, so M1 refuses although `app` has no direct edge
into rand_core. Ours adds crate `y` depending on serde 1.0.101 and
theirs (higher) has no `y` (condition b); a member manifest says
`serde = "<1.0.102"` (condition a); versions 1.0.101 and 2.0.0 (different class,
so M1 does not apply and the base rules apply); either version is a prerelease.

**M5. Each side added a different compatible version ([ADR 0026](../adr/0026-keep-the-higher-of-two-compatible-versions-the-branches-add.md)).**

Applies to a registry crate and a compatibility class in which base has no
version, ours has exactly one, theirs has exactly one, and the two differ. H is
the higher, from side S_H; L is the lower, from side S_L. The merge keeps H,
removes L and writes every edge into L as an edge into H, only if **all** hold:

1. *Releases of one source.* Both come from the same registry source and neither
   is a prerelease. Versions that differ only in build metadata have no higher
   one and are refused.
2. *Same resolved entry.* H and L have the same dependency ids, and every package
   reachable from them is the same (id, checksum, dependency ids) in both
   lockfiles.
3. *Same index description.* The index entries of H and L, each matched by name,
   version and checksum, have identical `features`, `features2`, `links` and
   dependencies other than development dependencies
   ([cargo-registry-index.md](cargo-registry-index.md), section 1).
4. *Every dependent of L is a registry package that admits H.* L has a dependent;
   each is a registry package of L's source whose own checksum-matched index
   entry lists the crate other than for development, each such listing with a
   requirement H satisfies. A path or git dependent refuses.
5. *A dependent both sides hold* is, with its edge into L read as into H, the
   same entry in both.
6. *Features.* The merged manifests select what S_H was resolved with (M1 e,
   with [ADR 0020](../adr/0020-read-links-only-for-ids-one-side-added-and-relax-identical-entries-in-c-and-m1.md)).
7. *Nothing new is requested.*
   - Every package of S_H's lockfile is in the merged set as S_H has it. A path
     package may gain edges into the packages D below.
   - The merged manifests differ from S_H's, in what they select, only by added
     plain registry declarations (no `features`, default features on, not
     optional), each of a package D that the declaring package depends on, with
     a requirement D satisfies. So S_L adds no other declaration, changes no
     `[features]` entry and removes nothing that S_H keeps; what both branches
     declare alike is S_H's own. Version requirements are not part of the
     selection.
   - Each other package D of the merged set is a registry package that base and
     S_H lack, and all its dependents are path packages that declare it that way.
   - For each D there is a registry package E of S_H, of the same source, that a
     path package of S_H depends on and declares plainly (every declaration of
     E's name in that manifest is a plain registry one that admits E). D's and
     E's index entries have identical `features` and `features2`, every
     dependency D lists other than for development is listed identically by E,
     and every dependency edge of D is also one of E.

Anything missing or unreadable refuses, as does an unavailable manifest while a
path package exists. The code stays R8, with the failed condition as its
`detail`, unless an earlier check refuses first: a cold index cache still refuses
with R15, and a path package changed by both branches with R6 or `FEATURES`. L
is not counted by R15, as for M1's lower version. A merge that
has several such crates needs the same S_H for all of them. V1 to V6 and the
reachability check of [ADR 0030](../adr/0030-refuse-when-one-branchs-requests-meet-what-the-other-changed.md)
run on the result; in the latter, a dependency of S_L on L counts as one on H
when the merged entry is compared with S_L's.

Accept case: ours adds `sha2` 0.11.1, which locks `digest` 0.11.3, and theirs
adds `md-5` 0.11.0, locked with `digest` 0.11.2. The two `digest` entries list
the same features and dependencies, and `md-5` requires `^0.11`: the merge keeps
0.11.3 and points `md-5` at it. Neighbor refuse cases: `md-5` requires
`=0.11.2`; the entry of 0.11.3 has one more optional dependency; `md-5` lists a
dependency `sha2` does not; theirs declares `md-5` with a feature selection; a
member depends on `digest` 0.11.2 itself; the index cache is cold.

**M2. Both sides changed the same path package's edges.**

Applies to a path package P (no source) whose resolved edges differ in ours and
theirs from base and from each other. Accept only if all hold:

- a. The merged edge set E is: base edges, plus edges each side added, minus edges each side removed, with the same-name target in ours versus theirs resolved only by M1. If both sides changed the target of the same name differently without M1: refuse.
- b. P is found in the merged manifest (4.5), and its dependency declarations are fully readable: names (using `package =` when renamed), requirement, `path`, `git` and `workspace = true` inheritance resolved against `[workspace.dependencies]` in the root manifest. Any form not read (unknown key, `[replace]` in any workspace manifest, a `[patch]` that is not read exactly or differs among the merged manifest, ours and theirs (4.5), one package declared with different sources): refuse.
- c. The set of distinct crate names in E equals the set declared in the manifest (all kinds: normal, dev, build, target-specific). One name with several resolved versions: refuse. A package declared more than once must have one source in every declaration (registry, the same `path`, or the same `git` URL and reference), and its edge must meet d for every declaration ([ADR 0036](../adr/0036-read-patch-and-repeated-declarations-in-m2.md)).
- d. Each registry edge's version satisfies the declared requirement. Each path edge points to a path package whose manifest path matches the declared `path`, and, when the declaration also has a `version` requirement, whose version (from the merged manifest of that package) satisfies it. A git edge of a git declaration is accepted only if identical in base, ours and theirs. A git edge of a registry declaration is accepted only under `[patch.crates-io]` (below).
- e. Every edge target exists in the merged set.
- f. Only edges (not P's own name or version) differ. P's `version` must equal in ours, theirs and the merged manifest.

**A patched registry declaration ([ADR 0036](../adr/0036-read-patch-and-repeated-declarations-in-m2.md)).**
A git edge (`git+<url>[?<branch|tag|rev>=<value>]#<commit>`) meets a registry
declaration only if all hold:

- The merged root manifest's `[patch.crates-io]` has exactly one entry for the
  crate: the key, or the `package` value when it has one. A table of any other
  name, including a URL, is not read for this.
- The entry has `git`, at most one of `branch`, `tag` and `rev`, optionally
  `package`, and no other key. Each is a string. The URL and the reference key
  and value equal the edge's, character for character, as for a source change
  (4.4, R12). The commit is not compared with the manifest.
- `[patch]` is equal in the merged manifest, ours and theirs (4.5).
- The version satisfies the declared requirement.
- The path package has the same edge in base, ours and theirs, and the git
  package's lockfile entry (checksum and dependencies) is the same in all three.

Accept case: base member `app` depends on serde; ours adds `anyhow`, theirs adds
`tracing`; the merged manifest lists serde, anyhow and tracing; all three
resolve in the merged set. Merge adds both edges.
Path-version pair: `app` declares `lib = { path = "lib", version = ">=1.0.0" }`
and both sides keep lib 1.0.0 (accept: edges combine). Refuse: ours bumps `lib`
to 2.0.0, theirs pins `=1.0.0` and adds `anyhow`; the path matches but 2.0.0
does not satisfy `=1.0.0` (condition d).
M2 also refuses a combination that makes a normal or build dependency cycle
through the package ([ADR
0035](../adr/0035-leave-dev-edges-out-of-the-cycle-check.md)). The check
follows the edges of ours and theirs, with the package's own as merged. It
skips an edge from a path package to a name when the merged manifest of that
package declares the name in dev-dependency tables only (`[dev-dependencies]`
or `[target.<cfg>.dev-dependencies]`, matched by package name, so `package =`
renames count). All other edges are followed: a name also declared as a normal
or build dependency (optional and target-specific ones included), a name the
manifest does not declare, any edge of a registry or git package, and any edge
of a path package whose merged manifest is not read. It also refuses one whose
merged `[features]`, membership or feature selection differs from either
branch's (comparison as in C(i), except that the plain declaration the branch
lacks may name a crate its lockfile does not hold or one with an identical
entry in both lockfiles; C(i) and M1 e allow the same, ADR 0020).
Neighbor refuse cases: the merged manifest lists a fourth dependency that
neither lockfile has an edge for (condition c); the merged manifest declares
`anyhow = "2"` but ours resolved 1.0.80 (d); the manifest of `app` cannot be
found, or its three-way text merge conflicts (b, fallback to base rules, which
refuse).

**M3. Prune packages that became unreachable.**

A non-path package X is dropped when all hold: X is removed on one side and
changed on the other, or X is left with no incoming edge after the merge of
every other id; X is reachable from a path package in each input file where it
appears (an input that already contains an unreachable non-path package:
refuse); and, after dropping X and re-checking, no remaining edge points at it.
Dependencies of X that then have no incoming edge and meet the same conditions
are dropped too, until stable. Needs no manifests.

Accept case: ours removes the only dependency on `old-crate` from a member;
theirs updates `old-crate`'s own dependency. `old-crate` is removed on one side
and changed on the other, and no remaining edge points to it. Merge drops it.
Neighbor refuse case: same shape, but another package in theirs still depends
on `old-crate`: the removal conflicts with a live edge (R5 stays).

**Feature comparisons: a new declaration of a locked crate with inert requests ([ADR 0025](../adr/0025-accept-a-new-declaration-when-the-other-branch-only-adds-inert-requests.md)).**

The comparisons of C, M1 e and M2 with a branch's manifests refuse a plain
registry declaration that one branch added when the other branch's lockfile holds the crate with an
entry that differs between the lockfiles (`FEATURES`). They do not refuse it at
once: the refusal is deferred to the merged set, where the declaration is
accepted if, with one branch taken as A and the other as S, all of these hold. If they
hold for neither choice of A, or cannot be checked, the merge is refused with
`FEATURES`.

1. *A's resolution is kept whole.* Every package of A's lockfile is in the
   merged set with A's checksum and dependency ids. A path package may have more
   ids than in A, only those of condition 4.
2. *Everything else is a closed addition.* Every other package of the merged set
   is a registry package that base and A lack, as S has it (checksum and edges),
   and its dependencies are all such packages. It has no edge into anything A
   holds, even a package both hold identically.
3. *The manifests add only plain declarations.* In the root manifest and every
   path package, the merged `[features]`, workspace members, resolver, edition
   and declarations (without version requirements) are A's, plus declarations
   that S added: registry, no `features`, default features on, not `optional`,
   named by no `[features]` entry (as `dep`, `dep:dep`, `dep/feature` or
   `dep?/feature`, by key or by crate name). Nothing A's manifests declare is
   missing or changed.
4. *Each added declaration is a closed addition or an inert request.* Every
   dependency a path package has in the merged set under the declared name and
   a version the declared requirement admits is a package of condition 2, or a
   package that A and S hold with the same checksum and dependency ids and whose
   index entry (matched by name, version and checksum, [cargo-registry-index.md](cargo-registry-index.md))
   has no `default` feature or an inert one. A feature is inert when every item of its list is
   the name of another inert feature of the same crate: no `dep:`, no `/`, no
   `?/`, no implicit feature of an optional dependency, and no feature of
   `features2`. Each dependency a path package gained is explained by an added
   declaration.

Under these conditions the merged feature graph is A's, plus packages that only
S's declarations reach and that reach nothing of A's, plus requests that
activate nothing. No activation of one branch meets a weak feature of the other.
A cold index cache refuses where condition 4 needs an entry. M5 does not use the
deferral: its own comparison stays as it was. D, F, B1, C's dependents check,
M2's other conditions, V1 to V6 and the check of ADR 0030 still apply.

Accept cases: ours adds `humantime` 2.4.0 and theirs adds `humantime` 1.3.0 with
`quick-error`, both new (al-10); ours declares `itoa = "=1.0.19"`, moving
`itoa`, and theirs adds a new crate (al-13) or declares `lazy_static`, which
the lockfile already holds and whose entry has no default feature (bat-13).
Neighbor refuse cases: the declaration has `features`, `default-features = false`
or `optional`, is a git or path dependency, or a `[features]` entry names the
crate; both branches move a locked package (bat-14); a package S adds depends on
a package A holds; the declared crate's `default` feature enables an optional
dependency, forwards to a dependency (`dep/feature`, `dep?/feature`) or is
written in `features2`; S removes a declaration or changes a feature selection;
the index cache is cold.

**Requests across the branches** ([ADR 0030](../adr/0030-refuse-when-one-branchs-requests-meet-what-the-other-changed.md)). A merged set that passes every other rule and check must also pass this, in the fallback too, or it is refused (`FEATURES`). Each branch is taken in turn as X and the other as S.

1. *What X newly asks for.* Start from every registry or git id X has and base lacks, every target X added to a package of base, every dependency of a path package X added, and the target of every declaration or `[features]` entry X added or changed in a path manifest (a version M1 drops is not a starting point). Over every package reachable from these in X's lockfile: refuse if base has the id and S does not; if S changed its entry and the merged entry lacks a dependency of X's; or if it depends on a version M1 drops.
2. *What X stopped asking for.* Start from every registry or git id of base that X lacks, every target X removed, and ([ADR 0032](../adr/0032-count-withdrawn-manifest-entries-as-withdrawn-requests.md), proposed) the targets of every declaration or `[features]` entry X removed or changed other than in the version requirement. Over every package reachable from these in base, crates M1 settles aside: refuse if S moved it to a new id X lacks, or it gained an edge only on S.

A package that joins or leaves the workspace counts with all its dependencies. The manifests are read only if walking from every dependency of every path package would refuse; if one is then unreadable, the refusal is R14.

### 4.3 Validation of the merged set (all must hold)

- V1. No duplicate (name, version, source).
- V2. Every edge resolves to exactly one package in the merged set.
- V3. Every non-path package is reachable from a path package.
- V4. No two registry packages of the same name and source are semver-compatible (owner decision). Rests on the [resolver docs](https://doc.rust-lang.org/cargo/reference/resolver.html#semver-compatibility); the 0.x rule is inferred from their examples. **Unverified by running Cargo.** The one case in which two such versions in the inputs do not refuse is rule M5 (4.2), which keeps only the higher one, so the merged set still satisfies V4.
- V5. Output sorted and canonical (section 5).
- V6. Native links. Cargo allows one package per `links` value (for example `sqlite3`, declared by both `libsqlite3-sys` and `sqlite3-src`), and `links` is in registry manifests, which are not in git. When one id was added only by ours (not in base) and a different id only by theirs, they have never been resolved together, so the merge needs the `links` proof of 4.5 ("Registry index cache"). A git id added by either side is always refused, since `links` cannot be read for git sources. An added path id is passed over at first and left to the proof over the merged set ([ADR 0034](../adr/0034-let-manifests-give-a-path-packages-links.md)); only added registry ids are looked up in the index at once. A git id that both ours and theirs hold is not read (ADR 0020): each side's resolution already held it with all its other packages, so it cannot collide with an id only one side added. The proof: every registry id in the merged set has an index entry matching name, version and checksum, every path package has a merged manifest that is read (not missing, unread or in conflict), and no two packages, path or registry, share a `links` value. Without the proof: refuse (R15). Ids both sides added identically, and additions by one side only, are not affected.

### 4.4 Cases that must be refused

- R1. Any input fails to parse, has no `version` key or a version other than 3 or 4, or the three versions differ.
- R2. Same id, different checksum.
- R3. Both sides bumped the same package to different versions **and** M1 does not apply (different compatibility class, prerelease, M1 condition a, b or e, rule F, the comparison of the shared dependents or the combination condition fails, manifests missing where needed).
- R4. Dangling edge in the merged set (the cargo#2302 shape): ours bumps serde 100 to 101, theirs adds `foo` with an edge to serde 100, and M1 does not prove `foo` against 101.
- R5. Package removed on one side and changed on the other, unless M3 applies.
- R6. A path package whose edges both sides changed, unless M2 applies. Also when manifests are unavailable.
- R7. Unreachable non-path package that M3 does not accept (already unreachable in an input).
- R8. Two semver-compatible registry versions of one crate in the merged set. Also two added versions that rule M5 does not prove can be one.
- R9. Ambiguous or unresolvable edge in an input; two path packages with the same name and version.
- R10. Any difference in `[[patch.unused]]`, `[root]`, `[metadata]` or `replace`, or any key we do not know.
- R11. Prerelease versus release difference on one package; any non-semver version string.
- R12. A source string changes for the same name and version, except a change of a non-path entry that one branch made alone ([ADR 0023](../adr/0023-accept-a-one-sided-git-source-change.md)). That change is a one-sided move from base's id to the moving branch's, accepted only if all of these hold:
  - *An unambiguous pair.* Base and the other branch have the name and version at the old source only, the moving branch at the new one only, neither is a path source, and the old and the new id are the only ids of that crate name the moving branch dropped and added.
  - *The other branch left the entry alone.* Its entry for the old id is byte-identical to base's and its dependencies resolve to the same ids.
  - *No new edge.* No entry of the other branch gains a dependency on the old or the new id (an entry that base lacks gains all of its own).
  - *The merged manifest declares the new source.* A path package depends on the new id in the moving branch's lockfile, and every path package with an edge into either id declares the crate, in every declaration in its merged manifest, from the new source. A git declaration matches `git+<url>[?<branch|tag|rev>=<value>]#<commit>` when the URL and the reference key and value are the declared ones, character for character (a `rev` is not matched by abbreviation or by the commit); the commit is the one the moving branch locked. A value with characters other than letters, digits, `.`, `_`, `-` and `/` is not compared, since Cargo may encode it in the lockfile. A registry declaration (the `registry` key is not read) matches the crates.io sources only. A source that no declaration shows, such as that of a git crate reached only through another crate, is not proven.
  - *F, B1 and C, as for a version bump.* The new entry keeps every dependency name (`FEATURES`; rule F's exception for a dropped dependency is for version bumps only), a declared requirement admits the version (`REQUIREMENT`), and the merged manifests select what the moving branch was resolved with (`FEATURES`). Without manifests the change is refused (R14), and a `[patch]` that differs between the branches refuses as before (R14). The other branch's own changes still need what they needed (a path package of its that lost or gained a dependency needs C against its manifests, which a changed declaration fails).

  A failed condition of the first four is R12. R15 applies to the new id as to any id only one branch added. A change made on both branches, even the same one, and disjoint sources added on both sides are refused. Examples: ours moves a `branch = "main"` git dependency to a new commit and theirs drops an unrelated dependency (accept); the merged manifest says `branch = "next"`, or still names the registry while the lockfile moved to git (refuse).
- R13. The merged lockfile satisfies the merged manifest for every part the rules above do not check (registry crates' requirements on each other, features). Not provable here; it is the job of the benchmark and CI check (section 6).
- R15. An id added only by ours and a different id added only by theirs, and either side's id is a git source, or the `links` proof (4.5) fails: the cache is absent, unreadable or in a format we cannot read exactly; a registry id has no entry, or its checksum differs from the entry's; a git source id that only one side holds is in the merged set; a path package's merged manifest is missing, unread or in conflict; or two packages share a `links` value. Examples: ours adds git crate `native-a` to member a and theirs git crate `native-b` to member b, both `links = "sqlite3"` (always refused); ours adds `libgit2-sys` 0.11 and theirs 0.12 (both `links = "git2"`), or ours adds `libsqlite3-sys` and theirs `sqlite3-src` (both `links = "sqlite3"`).
- Codes of the manifest rules in `lockmerge-cargo` that the list above does not number: `DOWNGRADE` (rule D), `FEATURES` (rules C and F: the merged manifests may select features the taken entry was not resolved with, or the entry lacks a dependency another version has, other than a one-sided bump of a registry crate whose new version's index entry does not list that dependency except as a development dependency ([ADR 0024](../adr/0024-accept-a-dropped-dependency-the-index-never-lists.md), [ADR 0027](../adr/0027-let-m1-accept-a-dependency-the-higher-version-never-lists.md))) and `REQUIREMENT` (rule B1: a merged path manifest does not admit the version taken). When M1's conditions fail the refusal is R3; when M2's fail, R6.
- R14. A manifest is needed by a rule and any of the following holds: the commits are not identifiable (4.5), a manifest is missing on any side (other than an added workspace crate that meets the conditions of 4.5), the text merge of a manifest conflicts, a path package in the lockfile cannot be mapped to exactly one manifest with the same name and version, or the manifest uses a form we do not read. Refuse the rule (B1 refuses the merge when a version change needs a manifest) and apply the base rules.

Neighbors that **merge** (each needs its own test): both sides add the same
crates; one side adds crates and the other none; both add the same entry byte-identically; one side bumps and the other
does not touch it; one side removes an unused crate and the other did not touch
it; two versions of one crate that are not semver-compatible (0.6.5 and 0.7.3
of rand) when base already has both, or when only one side adds one of them
(V6 accept; the neighboring refusal is the `libgit2-sys` 0.11 and 0.12 case, and
the `libsqlite3-sys` and `sqlite3-src` case, R15).

### 4.5 Reading manifests from git objects

The charter and the owner's decision (ADR 0003) allow reading `Cargo.toml` from
git objects, never from the working tree. The driver stays one step: it runs
once per conflicted file, when git invokes it. ADR 0010 amends ADR 0003 on how
the commits are found.

**What exists at driver time.** `MERGE_HEAD`, `REBASE_HEAD`,
`CHERRY_PICK_HEAD` and `REVERT_HEAD` are not written yet when git runs the
driver (git writes them after the merge attempt: `builtin/merge.c`,
`sequencer.c`). The owner probed this on git 2.50.1. The driver instead reads
the arguments `%S %X %Y` and the environment that git gives it. The driver is
started with the repository top level as its working directory and `GIT_DIR`
unset (probed on git 2.50.1).

**Identifying the commits, per operation** (probed on git 2.50.1):

| Operation | ours | theirs | base | Evidence |
| --- | --- | --- | --- | --- |
| `git merge` | `HEAD` (`%X` is `HEAD`) | the full sha in the environment variable `GITHEAD_<full sha>=<branch name>` whose value equals `%Y` | `%S`, the short sha of the merge base | exactly one `GITHEAD_` variable matches `%Y` |
| `git cherry-pick` | `HEAD` | `%Y` is `<short sha> (<subject or ref>)`: the commit being applied | the first parent of theirs; `%S` is `parent of <short sha> (<subject or ref>)` | the sha in `%S` must equal the sha in `%Y`; theirs must have exactly one parent (a merge commit picked with `-m N` names no selected parent in the label, so it is unidentifiable) |
| `git rebase` (merge backend) | `HEAD` is the upstream plus commits replayed so far (rebase swaps the sides, so `%A` holds it) | as cherry-pick: the commit being replayed | as cherry-pick | same shape as cherry-pick |
| `git revert` | not probed; handled only if a test establishes the label shape | | | otherwise unidentifiable |
| `git merge-tree --write-tree`, `git merge-file`, `git stash`, `--apply` rebase backend, anything else | not identifiable | | | no manifest rules |

**Proof of ours.** `HEAD` is ours only if it is what git actually merged
into. `git cherry-pick -n` and similar start from the index, which can differ
from `HEAD` (a staged manifest change that the lockfile does not reflect). The
driver enables manifest rules only if the lockfile blob of `HEAD` at `%P` equals
the bytes of `%A` and `git diff --cached --quiet HEAD` reports no staged
difference (also the manifests it reads). If either check fails or cannot be
run, there are no manifest rules (4.6). Whether the on-disk index reflects the
starting state at driver time is **unverified**; a test must establish it.

The driver resolves each sha with `git rev-parse --verify` and refuses an
ambiguous short sha. Ours is `HEAD`, resolved the same way. A merge that has
several merge bases (a virtual ancestor), a label that does not have exactly the
expected shape, an unknown operation, or any object that cannot be read:
nothing is identified, and there are no manifest rules for that file (4.6).
When the commits are identified, the base and theirs commits come from the
labels, not from a search of history, so nothing is guessed.

Git does not document these label formats as stable. ADR 0010 therefore
requires tests that run real `git merge`, `rebase`, `cherry-pick` and `revert`
in a temporary repository, pinned to several git versions in CI (at least the
oldest supported and the newest), and a driver that refuses manifest rules when
a label does not match the expected shape.

Sources: [gitattributes, custom merge driver](https://git-scm.com/docs/gitattributes) (the driver gets `%O %A %B %L %P %S %X %Y`, writes its result into the `%A` file), [git-rebase](https://git-scm.com/docs/git-rebase), [builtin/merge.c](https://github.com/git/git/blob/master/builtin/merge.c), [sequencer.c](https://github.com/git/git/blob/master/sequencer.c), and the owner's probe on git 2.50.1.

**The merged manifest.** For each manifest a rule needs, the driver reads the
blobs of base, ours and theirs with `git cat-file` and runs `git merge-file -p`
on the three. A clean result is the merged manifest. A conflict, or a manifest
missing on any side, means no manifest rules for the whole lockfile (R14),
except for the one conflict shape of rule M4 and an added workspace crate
(both below). A clean result is
exactly the text that git itself produces for those manifests when its merge
is clean, so it is not a dependency-level merge of our own. The index content is not
read (stage 0 does not exist at driver time); the one use of the index is the comparison `git diff --cached --quiet HEAD` of "Proof of ours", and the working tree is never
read: the result depends only on the three inputs and the git objects.

**A conflict of two insertions (M4, ADR 0019).** On a conflict the driver runs
`git merge-file -p --diff3` once more and reads the hunks. The manifest is
treated as merged only if **every** hunk is an insertion by both sides at one
base position (the base part is empty, neither side's part is), each side's
lines are whole `key = value` entries that each parse on their own, all inside
one `[dependencies]`, `[dev-dependencies]` or `[build-dependencies]` table (or
its `[target.<cfg>.*]` form), no key is inserted by both sides or is already in
the table, and the result parses with each key in the table its header names.
The merged manifest is the unchanged text with each hunk replaced by ours'
lines and then theirs'. A hunk that edits or removes a line, another table, a
table-style `[dependencies.<name>]` section, a repeated key, a value over
several lines or a hunk outside a table keeps the behavior above (R14). Git
still leaves `Cargo.toml` conflicted: the merged lockfile is proven for the
resolution that keeps both insertions, any other resolution is caught by CI's
`cargo --locked`, and the driver says so on stderr ("Cargo.toml has a merge
conflict; the merged Cargo.lock assumes both added dependencies are kept.").

**Finding manifests.** Take the directory of the lockfile (`%P`). Read its
`Cargo.toml` from each of the three trees. A virtual workspace has `[workspace]`
without `[package]`. Expand `members` and `exclude` globs against
`git ls-tree -r` of the same tree. Add every `path = ` dependency target read
from those manifests. Map each path package (no `source`) in each lockfile to
exactly one manifest with the same `name` and `version` (`version.workspace =
true` resolves against `[workspace.package]`; anything unreadable is R14). All
members must map, in all three lockfiles; else R14 for the whole file.

Implementation (`lockmerge-cargo`, #37). The format reads manifests through
`lockmerge_core::Manifests`, which has no directory listing, so a `members`
entry is read as a literal path or as `<directory>/*`, where each candidate is
the directory named like a path package of the lockfiles (its manifest must
hold that package name); `exclude` must be literal. Any other glob, an
unlisted member, a `[replace]` table, a dependency key not read
(`registry`, `artifact`, `default_features`, ...) and a path that leaves the
repository are unread: R14.

**An added workspace crate**
([ADR 0037](../adr/0037-accept-a-new-workspace-crate-that-cannot-interact.md)).
The merged manifest of a path is one branch's file when base and the other
branch have no entry at it (`git ls-tree`), the file is a regular file, and
neither branch deletes or changes the type of any `Cargo.toml` of base
(`git diff-tree -r --no-renames --diff-filter=DT`, so a rename counts). Also,
every directory of base above the path is still a directory in the other
branch; otherwise git's directory-rename handling (`merge.directoryRenames`)
may move the added file. Every
such manifest that is loaded must meet all of the following, else the merged
manifests are unread (R14). "The other branch" is the one that did not add it.

- It is not the workspace root, and the adding branch's lockfile has its
  package. No package of that name is in base's or the other branch's lockfile.
- Read under the merged workspace it gives the same name, version, edition,
  resolver, `links`, `[features]` and declarations, version requirements
  included, as under the adding branch's.
- No `[workspace] members` glob is one base lacks, and `exclude` is the same in
  base, ours, theirs and the merge.
- Each declaration resolves to a dependency of the package in the adding
  branch's lockfile. Its crate name is not in the other branch's lockfile, or
  it is a plain registry or path declaration whose target both lockfiles hold
  with the same checksum and dependency ids, and the target has no `default`
  feature or an inert one (every item is another inert feature of the same
  crate). A registry target's features come from the index, a path target's
  from its merged manifest. A git target is refused.
- No item of its `[features]` table names a dependency whose crate is in the
  other branch's lockfile.

The comparisons with the other branch's manifests (M1 e, M2, C) then skip the
added manifest and accept its new literal `members` entry and new plain path
declarations of it. The comparisons of M5 and of ADR 0025 do not, and refuse.
ADR 0030's check applies unchanged. No index field or manifest key is read that
the rules above do not already read.

**Inherited declarations.** A declaration with `workspace = true` may have only
the keys `features`, `optional` and `default-features`
([ADR 0033](../adr/0033-read-an-inherited-default-features.md)). Its features
are the workspace's plus its own. Its effective default features follow Cargo
(crate `cargo` 0.91.0, `inner_dependency_inherit_with`, read and not run); an
unset workspace `default-features` means on:

| Member `default-features` | Workspace `default-features` | Read as |
| --- | --- | --- |
| `true` | any | on |
| `false` | `false` | off |
| unset | any | the workspace value |
| `false` | `true` or unset | unread: ignored with a warning, or an error in edition 2024 |

Any other key beside `workspace = true`, the spelling `default_features` in
either table and a value that is not a boolean are unread: R14.

The root manifest's `[patch.<source>]` tables are read exactly ([ADR 0018](../adr/0018-read-patch-exactly-and-accept-one-sided-path-crate-version-moves.md)):
each entry has only the keys `version`, `path`, `git`, `branch`, `tag`, `rev`,
`package`, `registry`, `features`, `default-features` and `optional`, and one
source; paths are normalized and the manifests they point at are found like path
dependencies. The manifest rules run only if the merged `[patch]` equals ours'
and theirs' (same sources, crates and declarations); otherwise R14. A `[patch]` in
a member manifest, an unknown key or a wrong type is unread: R14. A member removed on one side has no merged
manifest, so the manifest rules refuse for that file (R14). Rules that compare
against what a side was resolved with (M1 e, C) read that side's own manifest
through `Manifests::side`, which the driver answers from the side's commit.

**Registry index cache (links proof, dropped dependencies).** The one input
besides git objects. It is read in four situations: when R15's trigger holds
(4.4), for every registry id in the merged set; when a one-sided bump or an
M1 bump of a registry crate drops a dependency name (rule F, 4.2), for the new
or higher version; for rule M5, for the two versions and their dependents; and
for an inert request ([ADR 0025](../adr/0025-accept-a-new-declaration-when-the-other-branch-only-adds-inert-requests.md),
4.2), for the declared crate. The
driver reads, read-only and offline, Cargo's local registry index cache under
`CARGO_HOME` (default `~/.cargo`), `registry/index/<registry>/...`. It
never fetches, never writes the cache and never runs Cargo. It covers the
sparse index cache (`.cache/<prefix>/<name>`, a binary file whose header and
per-version records the code task must verify against real files) and the git
index (JSON lines per crate), and refuses for any layout or header it cannot
read exactly. An entry counts only if its name and version match the id **and**
its `cksum` equals the lockfile's checksum; that makes it proof, not a guess.
All registry directories are searched, so no registry-name hash is computed;
disagreeing `links` between directories refuses. The entry's `links` value (or
its absence) is read. The `links` of a path package is the `links` key of the `[package]` table
of its merged manifest, a string (any other form is unread; absent means
none) (4.5); git source ids refuse, except one that ours and theirs both hold (ADR 0020). The merge is accepted only if every id has a
matching entry and no two packages share a `links` value. This widens the
"manifests from git objects only" rule of ADR 0003 and ADR 0010 for this one
input. The result depends on the cache being present, but a missing cache only
causes refusals, never a different merge. Tests: cache present and links-free
(accept); a git id held by both sides (accept, ADR 0020); a git id added by either side (refuse); shared `links` (refuse); checksum mismatch (refuse); cache absent
(refuse); unknown cache format (refuse).

For rule F, an entry counts in the same way, and the names of its dependencies
and their kinds are read ([cargo-registry-index.md](cargo-registry-index.md)).
If several directories have a matching record, none may list a dropped name
other than as a development dependency. Without such
a record, or with dependencies that are not read exactly, F refuses
(`FEATURES`).

**Tools.** Shell out to the `git` executable (`rev-parse`, `cat-file`,
`ls-tree`, `merge-file`); no git library. Parse with `toml_edit` and `semver`,
both approved by the owner. Both are, to my knowledge, MIT OR Apache-2.0; the
code task states each crate and its license in its PR (standing rule 6).

### 4.6 Fallback

Whenever the commits are not identified (4.5), or a manifest cannot be read,
is missing on a side, or does not merge cleanly as text (other than the insertions of M4), run the base rules of
4.2 only, for the whole file. M3 and the registry-dependents part of M1
(conditions b to d, when no path package exists at all, since features can come
from any member, see condition e) still apply, with D, F and V6, since they need
no manifest (V6's proof reads the registry index cache; without it, R15 refuses. F reads it for a dropped dependency; without it, F refuses). M2, the path-dependents part of M1, B1 (for a crate with a path dependent) and a one-sided source change (R12) refuse (R14).

### 4.7 Accept and refuse tests (one pair per rule)

| Rule | Accept test | Neighbor refuse test |
| --- | --- | --- |
| M1 | serde bumped 100 to 101 and 102, dependents all in the 102 side; a package without an edge into serde differs because the branch with the higher version also moved its dependency | derive enabled only on the lower side; extra dependent only on the 101 side; or member requirement `<1.0.102`; or 1.0.101 vs 2.0.0; a dependent of serde differs in more than its edge into it; the branch with the lower version changed another package, or removed a package, dependency or declaration that the other keeps |
| M5 | two added crates lock `digest` 0.11.2 and 0.11.3, with identical index descriptions, and the one on the lower version admits the higher and requests nothing the other does not: 0.11.3 is kept | the requirement excludes 0.11.3; the descriptions differ; the dependency below differs; a feature selection or a changed package on the lower side; a path or git dependent; a cold index cache |
| Feature comparisons (ADR 0025) | ours declares `itoa = "=1.0.1"`, moving the locked `itoa`, and theirs declares `lazy_static`, which both lockfiles hold alike and whose entry has no default feature (or a default of inert features): both declarations are kept; or theirs adds a new crate with no dependency | the entry's `default` enables an optional dependency, forwards (`dep/feature`, `dep?/feature`) or is in `features2`; the added crate depends on a package ours holds; both branches move a locked package; the declaration selects features, is optional or is named by a `[features]` entry; a declaration of ours is removed; a cold index cache |
| M2 | member gets `anyhow` from ours and `tracing` from theirs; merged manifest lists both | merged manifest lists an extra dependency; or requirement not met by the resolved version, or a path target outside its `version` requirement; or manifest unavailable, or its text merge conflicts in any shape but the insertions of M4 |
| M2, patched and repeated declarations (ADR 0036) | a registry declaration whose edge is the git package `[patch.crates-io]` names; a path declared with a `version` in `[dependencies]` and without one in `[dev-dependencies]` | another URL or reference; `[patch]` differs between the sides; the patched entry differs between inputs; a patch of another registry; declarations with different sources; one requirement not met; two versions |
| M4 | both sides add a different dependency at the end of one member's `[dependencies]`; the text merge conflicts, both entries are kept, ours first | a hunk that edits a base line; another table; `[dependencies.<name>]`; a key both add or already there; a value over several lines; two hunks where one is an edit |
| D | neither side changes a feature declaration, one-sided upgrade 0.8.4 to 0.8.5 (with another branch's feature change C refuses even an upgrade, as C(i) says) | one-sided downgrade to 0.8.3 |
| F | rand_core bumped on both sides, same dependency names; a one-sided or M1 bump drops a dependency the new version's index entry never lists or lists only as a development dependency | 0.6.4 lacks `getrandom` that ours' 0.6.3 has (also with manifests unavailable; also one-sided; also via a changed dependent); the entry of the new version lists the dropped name as a normal or build dependency in any form, is missing or is unreadable |
| V6 | cache present, both added crates links-free; or only one side adds a crate; or an added path package whose `links` no other package has | shared `links` (`libsqlite3-sys` and `sqlite3-src`, or with a path package); checksum mismatch; cache absent; unknown cache format; an added git id; a path package whose merged manifest is missing, unread or in conflict |
| C | cross-class upgrade when the other side changed no feature selection | other side enables a feature the new class lacks; direct forwarding (`legacy = ["rand/min_const_gen"]`) and bridge forwarding (`legacy = ["bridge/legacy"]`) with rand 0.8 to 0.9; manifests unavailable |
| B1 | one-sided serde bump; other side adds a crate to another member | other side pins `=1.0.100` in a manifest only |
| M3 | only dependent removed by ours, entry changed by theirs | another package still depends on it |
| R12 | one-sided commit change of a git dependency declared from a branch; other side drops an unrelated dependency | merged manifest declares another branch, URL or source kind; the other side changed the entry or gained an edge into it; changed on both sides |

Manifest handling has its own tests (4.5): a manifest whose three-way text
merge conflicts falls back to lockfile-only rules; a working tree that differs
from the git objects does not change the result; a label that does not match
the expected shape, several merge bases and an unknown operation give no
manifest rules; `cherry-pick -m 2` of a merge commit (manifest rules must not
run); `cherry-pick -n` with a staged manifest pin that `HEAD` lacks (manifest
rules must not run).

### 4.8 Estimates per rule (the owner's 7 reachable conflicts)

The estimates are bounds from the numbers the owner gave for the 12 real
conflicts of the mergiraf run (5 were re-resolved by the merger with ids on
neither side and are refused by design; 7 are reachable), not measurements.

| Step | Resolved of 7 | Rate | Needs manifests |
| --- | --- | --- | --- |
| Base rules (refuse anything both sides touched) | 2 | 29% | no |
| M1 plus M2 together | +2, so 4 | 57% | M1 only for path dependents; M2 always |
| M1 alone | 0 to 2 | not separable from the data given | partly |
| M2 alone | 0 to 2 (M1 plus M2 is 2) | not separable | yes |
| M3 | +1 to 2, so 5 to 6 | 71% to 86% | no |

- 4 of 7 is 57%, below the 60% target, and with 7 cases the target means at least 5. **M3 is required; M1 plus M2 are not enough.**
- When manifests cannot be found, the guaranteed part is the base rules, M3 and the lockfile-only part of M1: 3 to 6 of 7 (43% to 86%). With the commits identified from `%S %X %Y` and `GITHEAD_<sha>` (4.5), the manifest rules run in the same step, so this range is the fallback case only.
- The 90% bar for two branches each adding different crates depends on M2, because the typical case has both branches adding a dependency to the same member. Lockfile-only rules refuse it (R6). Even when M2 succeeds, V6/R15 refuses it unless the registry index cache proves the added crates links-free (4.5): with a cold or absent cache (a fresh CI runner, a first merge) most such merges are refused, so the agent-style rate depends on the cache being warm and must be reported with and without it. No data exists for this; it needs its own corpus.
- Each rule shows its own row in the benchmark so the split can be measured.
- With n = 7 and 12, the rates carry large uncertainty; one case moves a rate by 14 points.

**How the bars are judged (owner decision; the corpus is defined in #11,
docs/02-oracle.md and ADRs 0005 to 0007).** v1 is declared at 60% or more of at
least 40 reachable real Cargo.lock conflicts, extracted by hand from public
repositories and classified reachable or re-resolved, with a 95% lower bound of
at least 50%, and at 90% or more on the agent-style corpus (a hand-built set in
`tests/fixtures/cargo-agent/`, made owner-side). Zero wrong merges is the hard
gate. The 7 reachable cases stay as a regression set with per-rule attribution.

## 5. Exact serialization

From `serialize_resolve` and the schema:

- Header: `# This file is automatically @generated by Cargo.` then `# It is not intended for manual editing.` Other leading `#` comment lines are preserved.
- Then `version = N`, then a blank line (V1 and V2 emit no `version` line).
- Each entry: `[[package]]`, fields in the order `name`, `version`, `source`, `checksum`, `dependencies`, then a blank line. `dependencies` is a multi-line array: one quoted string per line, one-space indent, each ending in a comma, closing `]`. Basic quotes.
- Packages sorted by `PackageId` order: name, then version (semver), then source. The source-ordering rule is unverified. Our output rule: sort by (name, semver version); if two ids tie, refuse unless their relative order is the same in an input that has both.
- Each package's `dependencies` is sorted by the fields of the edge text (name, then version as text, then source), not by semver: `rand 0.10.0` comes before `rand 0.8.5`, while the packages themselves are in semver order (checked against 460 real version 3 and 4 lockfiles packaged in crates.io releases; nine are kept in `tests/fixtures/roundtrip/cargo/`).
- `[[patch.unused]]` entries, if any, follow, sorted.
- Trailing blank lines are trimmed on V2 and later: the file ends with exactly one `\n`.
- Cargo does not rewrite a file whose lines equal the output (`are_equal_lockfiles`).

**Round-trip rule:** return unchanged files byte for byte. Do not re-serialize
through a TOML library; keep each entry's original text and replace only
entries that changed, writing edges in canonical (shortest) form for the merged
set. Fixtures must come from real repositories (standing rule 4). These rules
have not been diffed against real Cargo output.

## 6. Validity check

- **Driver:** offline structural checks V1 to V5. No Cargo.
- **Benchmark and CI:** `cargo metadata --locked --offline --format-version 1` in a checkout of the merged tree. `--locked` fails if Cargo would change the lockfile; `--offline` forbids the network ([docs](https://doc.rust-lang.org/cargo/commands/cargo-metadata.html)). A warm cache (`cargo fetch` beforehand) is the documented route; the docs do not say what must be cached. **Unverified: not run.** Without `--no-deps` it needs downloaded crate sources, and Cargo reads target files (such as `src/lib.rs`), so it needs the full tree, not only manifests. `--no-deps` is cheaper and proves less.
- `cargo generate-lockfile` is not a check: it re-resolves and may change versions.
- Opt-in runtime use: ADR 0009 (not v1).

## 7. Known pitfalls

- [cargo#2302](https://github.com/rust-lang/cargo/issues/2302): a merge left `matches 0.1.1` referenced with no package entry. Closed 2019-02-06 as fixed by #5831, which makes Cargo recover. Cargo recovering is not proof for us; R4 refuses.
- [cargo#7070](https://github.com/rust-lang/cargo/pull/7070) (V2): moved checksums out of `[metadata]` and shortened edges. The shortened edges are what make text merges unsafe.
- Mergiraf with TOML forced produced duplicate packages and dangling or ambiguous edges in 5 of 12 real conflicts (prior-art section 7).
- The owner's data on those 12 (2026-11-20): 5 were re-resolved by the merger (the committed lockfile has ids on neither side, for example fd's clap 4.0.18, lapce b998c1f3a5 with 47 new ids). No driver can reproduce them, so refusing is correct. 7 are reachable.
- The [FAQ](https://doc.rust-lang.org/cargo/faq.html) recommends resetting to "yours" and running `cargo check` or `cargo tree`; that needs Cargo, a manifest and often the network (this corrects prior-art section 4).
- Never emit `[metadata]` on V2 and later.
- Merged-manifest trap: the lockfile proof is relative to the text merge of the manifests. If the user later edits `Cargo.toml` differently, the lockfile may no longer match; CI's `--locked` check catches it.
- The `%S`, `%X` and `%Y` label formats are not documented as stable by git (4.5); a git release can change them. The driver then finds no commits and falls back.

## 8. Verification gaps

- Cargo and Git sources were read through a summarizing tool, not line by line.
- Unrun: `cargo metadata --offline` cache behavior; whether the lockfile lists optional and dev edges (assumed, M2 refuses if wrong); the 0.x unification rule (V4).
- Source sort order, array formatting and V4 URL encoding were not checked against real files.
- The label shapes in 4.5 were probed once by the owner, on git 2.50.1, for merge, cherry-pick and rebase (merge backend). `git revert`, the `--apply` rebase backend and `git stash` are not probed; other git versions are unchecked.
- The per-rule estimates in 4.8 are bounds, not measurements.

## 9. Open decisions

Decided by the owner on 2026-11-20: one-step driver (no `lockmerge resolve` in
v1), merged manifest by `git merge-file`, M1 proof by identity for registry and
git dependents, M3 accepted, shell out to `git`, `toml_edit` and `semver`
approved, and the corpus for the 60% and 90% bars deferred to #11. Still open:
the label shapes of `git revert` and other git versions (tests in CI settle
them), and the verification gaps in section 8.
