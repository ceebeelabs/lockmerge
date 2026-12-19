//! A feature request is resolved only against the versions of the branch that
//! made it (ADR 0030). This check refuses a merge in which one branch's new or
//! withdrawn requests reach a package the other branch changed.
//!
//! Each branch is taken in turn as X and the other as S:
//!
//! 1. What X newly asks for, walked in X's lockfile ([`newly_asked`]).
//! 2. What X stopped asking for, walked in base ([`withdrawn`]).
//!
//! The walks start from what the lockfiles show and from the path manifest
//! entries X changed. Every manifest entry of a path package can only name one
//! of that package's dependencies, so walking from all of them is an upper
//! bound of the manifest starting points: when that passes, the manifests
//! cannot change the verdict and are not read. Otherwise they are, and if one
//! cannot be read the merge is refused.

use crate::codes::{self, FEATURES};
use crate::manifest::{Manifest, Unread, dir_of, join, parse};
use crate::model::{Id, Lock, Package};
use crate::moves::from_fail;
use crate::parse::role_name;
use crate::rules::{crate_source, refusal};
use crate::shared::{Fail, Shared};
use lockmerge_core::{Context, Draft, Refusal, Role};
use std::collections::{BTreeMap, BTreeSet};

/// A package the check cannot allow a request to reach, and why.
#[derive(Debug, PartialEq, Eq)]
struct Met {
    id: Id,
    why: String,
}

/// Where the walks of one branch start.
#[derive(Default)]
struct Starts {
    /// Ids of X's lockfile that X asks for.
    new: BTreeSet<Id>,
    /// Ids of base that X stopped asking for.
    gone: BTreeSet<Id>,
}

impl Starts {
    fn extend(&mut self, other: Starts) {
        self.new.extend(other.new);
        self.gone.extend(other.gone);
    }
}

/// The refusal of the check on the merged set, if any. It is the same for
/// whichever branch is ours, except for the branch it names.
pub(crate) fn check(draft: &Draft<Id, Package>, sh: &Shared, cx: &Context<'_>) -> Option<Refusal> {
    let merged: BTreeMap<&Id, &Package> = draft.iter().collect();
    let sides = [(Role::Ours, Role::Theirs), (Role::Theirs, Role::Ours)];
    let walk = |x: Role, s: Role, starts: &Starts| -> Option<Met> {
        let [base, mine, other] = [Role::Base, x, s].map(|r| sh.model(r));
        let m1 = M1::of(sh);
        let m5 = |edges: &BTreeSet<Id>| sh.repointed(edges);
        newly_asked(base, mine, other, &merged, &m1, &m5, &starts.new)
            .or_else(|| withdrawn(base, mine, other, &m1, &starts.gone))
    };
    let facts = |x: Role| vec![("branch", role_name(x).to_string())];
    let refuse = |x: Role, met: Met| {
        let mut f = facts(x);
        f.push(("detail", met.why));
        refusal(FEATURES, met.id.to_string(), f)
    };

    // What the lockfiles alone show.
    let mut starts: Vec<Starts> = Vec::new();
    for (x, s) in sides {
        let found = lock_starts(sh.model(Role::Base), sh.model(x), &M1::of(sh));
        if let Some(met) = walk(x, s, &found) {
            return Some(refuse(x, met));
        }
        starts.push(found);
    }

    // The manifest starting points, only where they could matter.
    for ((x, s), mut found) in sides.into_iter().zip(starts) {
        let mut bound = Starts {
            new: path_targets(sh.model(x)),
            gone: path_targets(sh.model(Role::Base)),
        };
        bound.new.retain(|id| !M1::of(sh).dropped(id));
        bound.extend(Starts {
            new: found.new.clone(),
            gone: found.gone.clone(),
        });
        let Some(possible) = walk(x, s, &bound) else {
            continue;
        };
        match manifest_starts(sh, cx, x) {
            Ok(mut asked) => {
                asked.new.retain(|id| !M1::of(sh).dropped(id));
                found.extend(asked);
                if let Some(met) = walk(x, s, &found) {
                    return Some(refuse(x, met));
                }
            }
            Err(fail) => {
                let why = format!(
                    "{}; without the manifests of this branch it is not known whether it asks: {}",
                    fail.text(),
                    possible.why
                );
                let fail = match fail {
                    Fail::Manifests(_) => Fail::Manifests(why),
                    Fail::Rule(_) => Fail::Rule(why),
                };
                return Some(from_fail(
                    codes::FEATURES,
                    possible.id.to_string(),
                    &fail,
                    facts(x),
                ));
            }
        }
    }
    None
}

/// The crates M1 settles: both branches moved them, and the merge keeps the
/// higher version.
struct M1 {
    /// The ids the merge drops.
    low: BTreeSet<Id>,
    /// Each crate's name and source, with the higher id.
    high: Vec<Id>,
}

impl M1 {
    fn of(sh: &Shared) -> M1 {
        let groups = sh.groups.borrow();
        M1 {
            low: groups.iter().map(|g| g.low.clone()).collect(),
            high: groups.iter().map(|g| g.high.clone()).collect(),
        }
    }

    fn dropped(&self, id: &Id) -> bool {
        self.low.contains(id)
    }

    fn high_of(&self, id: &Id) -> Option<&Id> {
        self.high
            .iter()
            .find(|h| h.name == id.name && crate_source(h) == crate_source(id))
    }

    /// `edges` with every version of a crate M1 settles read as the one kept.
    fn normalized<'a>(&'a self, edges: &'a BTreeSet<Id>) -> BTreeSet<&'a Id> {
        edges.iter().map(|e| self.high_of(e).unwrap_or(e)).collect()
    }
}

/// The starting points the lockfiles show: the registry and git ids X has and
/// base lacks, and those of base X lacks; the targets X added to and removed
/// from a package of base; and, since base has no entry to compare, every
/// target of a path package X added or removed. A version M1 drops starts no
/// walk of what X asks for.
fn lock_starts(base: &Lock, x: &Lock, m1: &M1) -> Starts {
    let mut out = Starts::default();
    for (id, p) in &x.packages {
        match base.packages.get(id) {
            None => {
                if id.is_path() {
                    out.new.extend(p.edges.iter().cloned());
                } else {
                    out.new.insert(id.clone());
                }
            }
            Some(before) => {
                out.new.extend(p.edges.difference(&before.edges).cloned());
                out.gone.extend(before.edges.difference(&p.edges).cloned());
            }
        }
    }
    for (id, p) in &base.packages {
        if !x.packages.contains_key(id) {
            if id.is_path() {
                out.gone.extend(p.edges.iter().cloned());
            } else {
                out.gone.insert(id.clone());
            }
        }
    }
    out.new.retain(|id| !m1.dropped(id));
    out
}

/// Every target of every path package.
fn path_targets(lock: &Lock) -> BTreeSet<Id> {
    lock.packages
        .iter()
        .filter(|(id, _)| id.is_path())
        .flat_map(|(_, p)| p.edges.iter().cloned())
        .collect()
}

/// Condition 1. No package reachable in X from a starting point may be one
/// that base has and S lacks, or one that S changed whose merged entry lacks a
/// dependency of X's entry (`m5` reads a version M5 drops as the one it keeps),
/// or a version M1 drops.
fn newly_asked(
    base: &Lock,
    x: &Lock,
    s: &Lock,
    merged: &BTreeMap<&Id, &Package>,
    m1: &M1,
    m5: &dyn Fn(&BTreeSet<Id>) -> BTreeSet<Id>,
    starts: &BTreeSet<Id>,
) -> Option<Met> {
    let mut seen: BTreeSet<&Id> = BTreeSet::new();
    let mut stack: Vec<&Id> = starts.iter().collect();
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        let met = |why: String| {
            Some(Met {
                id: id.clone(),
                why,
            })
        };
        let (before, theirs) = (base.packages.get(id), s.packages.get(id));
        if before.is_some() && theirs.is_none() {
            return met(format!(
                "this branch newly asks for {id}, which the other branch removed or moved"
            ));
        }
        let Some(mine) = x.packages.get(id) else {
            continue;
        };
        // No starting point is a dropped version, so one is only ever reached
        // through an edge.
        if let Some(low) = mine.edges.iter().find(|e| m1.dropped(e)) {
            return Some(Met {
                id: low.clone(),
                why: format!(
                    "this branch newly asks for {id}, which depends on {low}, which the merge drops for the higher version"
                ),
            });
        }
        if let Some(theirs) = theirs
            && before.unwrap_or(mine) != theirs
            && !merged
                .get(id)
                .is_some_and(|m| m5(&mine.edges).is_subset(&m.edges))
        {
            return met(format!(
                "this branch newly asks for {id}, which the other branch changed, and the merged entry lacks a dependency this branch resolved"
            ));
        }
        stack.extend(mine.edges.iter());
    }
    None
}

/// Condition 2. No package reachable in base from a starting point may be one
/// that S moved to a new id X lacks, or one that gained an edge only on S. A
/// crate M1 settles does not count.
fn withdrawn(base: &Lock, x: &Lock, s: &Lock, m1: &M1, starts: &BTreeSet<Id>) -> Option<Met> {
    let mut seen: BTreeSet<&Id> = BTreeSet::new();
    let mut stack: Vec<&Id> = starts.iter().collect();
    while let Some(id) = stack.pop() {
        let Some(before) = base.packages.get(id) else {
            continue;
        };
        if !seen.insert(id) {
            continue;
        }
        stack.extend(before.edges.iter());
        if m1.high_of(id).is_some() {
            continue;
        }
        let met = |why: String| {
            Some(Met {
                id: id.clone(),
                why,
            })
        };
        let Some(theirs) = s.packages.get(id) else {
            let moved = s.packages.keys().find(|n| {
                n.name == id.name
                    && crate_source(n) == crate_source(id)
                    && !base.packages.contains_key(*n)
                    && !x.packages.contains_key(*n)
            });
            match moved {
                Some(to) => {
                    return met(format!(
                        "this branch stopped asking for something that reaches {id}, which the other branch moved to {}",
                        to.version
                    ));
                }
                None => continue,
            }
        };
        let had = m1.normalized(&before.edges);
        let mine = x.packages.get(id).map(|p| m1.normalized(&p.edges));
        let gained = m1
            .normalized(&theirs.edges)
            .into_iter()
            .find(|e| !had.contains(e) && !mine.as_ref().is_some_and(|m| m.contains(e)));
        if let Some(edge) = gained {
            return met(format!(
                "this branch stopped asking for something that reaches {id}, which gained {edge} on the other branch only"
            ));
        }
    }
    None
}

/// The manifests of the path packages of one input, each with its id, keyed by
/// repository path, and the root's workspace lists.
struct Own {
    by_path: BTreeMap<String, (Id, Manifest)>,
    /// `members` and `exclude`, as repository paths.
    members: BTreeSet<String>,
    exclude: BTreeSet<String>,
}

fn own_manifests(sh: &Shared, cx: &Context<'_>, role: Role) -> Result<Own, Fail> {
    let found = sh.found(cx)?;
    let root_path = join(&found.root_dir, "Cargo.toml")?;
    let text = |path: &str| -> Result<String, Unread> {
        let bytes = cx
            .manifests
            .side(role, path)
            .map_err(|why| Unread(format!("{path}: {}", why.0)))?;
        String::from_utf8(bytes).map_err(|_| Unread(format!("{path} is not UTF-8")))
    };
    let root = parse(&text(&root_path)?, &found.root_dir, None)?;
    let ws = root.workspace.clone();
    let paths = |list: Option<&Vec<String>>| -> Result<BTreeSet<String>, Unread> {
        let dir = ws.as_ref().map_or("", |w| w.dir.as_str());
        list.into_iter().flatten().map(|e| join(dir, e)).collect()
    };
    let mut out = Own {
        by_path: BTreeMap::new(),
        members: paths(ws.as_ref().map(|w| &w.members))?,
        exclude: paths(ws.as_ref().map(|w| &w.exclude))?,
    };
    for id in sh.model(role).packages.keys().filter(|i| i.is_path()) {
        // A path package a branch moved to another version (ADR 0018) has its
        // manifest where the merged manifests have the new one.
        let location = found.packages.get(id).or_else(|| {
            found
                .superseded
                .contains(id)
                .then(|| found.packages.iter().find(|(n, _)| n.name == id.name))
                .flatten()
                .map(|(_, l)| l)
        });
        let Some((path, _)) = location else {
            return Err(Fail::Manifests(format!("no manifest for {id}")));
        };
        let manifest = if *path == root_path {
            root.clone()
        } else {
            parse(&text(path)?, dir_of(path), ws.as_ref())?
        };
        if manifest.name.as_deref() != Some(&id.name)
            || manifest.version.as_ref() != Some(&id.version)
        {
            return Err(Fail::Manifests(format!(
                "{path} is not the manifest of {id}"
            )));
        }
        out.by_path.insert(path.clone(), (id.clone(), manifest));
    }
    Ok(out)
}

/// Whether the directory `dir` is one a `members` entry names.
fn is_member(entry: &str, dir: &str) -> bool {
    match entry.strip_suffix('*') {
        Some(prefix) => dir
            .strip_prefix(prefix)
            .is_some_and(|rest| !rest.is_empty() && !rest.contains('/')),
        None => entry == dir,
    }
}

/// Whether `dir` is an `exclude` entry or inside one.
fn is_excluded(entry: &str, dir: &str) -> bool {
    dir.strip_prefix(entry)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// The keys of the dependencies the items of the `[features]` entry `name`
/// name, following the manifest's own features.
pub(crate) fn named_by(manifest: &Manifest, name: &str) -> Result<BTreeSet<String>, Fail> {
    let is_dep = |key: &str| manifest.deps.keys().any(|k| k.2 == key);
    let mut keys = BTreeSet::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut stack = vec![name];
    while let Some(feature) = stack.pop() {
        if !seen.insert(feature) {
            continue;
        }
        for item in manifest.features.get(feature).into_iter().flatten() {
            let (key, local) = if let Some(key) = item.strip_prefix("dep:") {
                (key, false)
            } else if let Some((key, _)) = item.split_once('/') {
                (key.strip_suffix('?').unwrap_or(key), false)
            } else {
                (item.as_str(), true)
            };
            if local && manifest.features.contains_key(key) {
                stack.push(key);
                // `default = ["x"]` may also name the dependency `x`.
                if !is_dep(key) {
                    continue;
                }
            }
            if !is_dep(key) {
                return Err(Fail::Manifests(format!(
                    "the feature item {item:?} names no dependency and no feature"
                )));
            }
            keys.insert(key.to_string());
        }
    }
    Ok(keys)
}

/// The targets in `lock` of the dependency `package` of the path package `id`.
fn targets_of<'a>(lock: &'a Lock, id: &Id, package: &'a str) -> impl Iterator<Item = Id> + 'a {
    lock.packages
        .get(id)
        .into_iter()
        .flat_map(|p| p.edges.iter())
        .filter(move |e| e.name == package)
        .cloned()
}

/// The targets in `lock` of the dependencies written under `keys`.
fn targets_of_keys(
    lock: &Lock,
    id: &Id,
    manifest: &Manifest,
    keys: &BTreeSet<String>,
) -> BTreeSet<Id> {
    manifest
        .deps
        .iter()
        .filter(|(k, _)| keys.contains(&k.2))
        .flat_map(|(_, d)| targets_of(lock, id, &d.package))
        .collect()
}

/// The starting points of the path manifests of the branch `role`: what it
/// asks for in the declarations and `[features]` entries it added or changed,
/// and what base asked for in those it removed or changed other than in the
/// version requirement. A package that joins or leaves the workspace counts
/// with all its dependencies.
fn manifest_starts(sh: &Shared, cx: &Context<'_>, role: Role) -> Result<Starts, Fail> {
    let (base, x) = (sh.model(Role::Base), sh.model(role));
    let (old, new) = (
        own_manifests(sh, cx, Role::Base)?,
        own_manifests(sh, cx, role)?,
    );
    let mut out = Starts::default();
    let all = |lock: &Lock, id: &Id| -> Vec<Id> {
        lock.packages
            .get(id)
            .into_iter()
            .flat_map(|p| p.edges.iter().cloned())
            .collect()
    };

    for (path, (id, manifest)) in &new.by_path {
        let before = old.by_path.get(path).map(|(_, m)| m);
        for (key, decl) in &manifest.deps {
            if before.and_then(|b| b.deps.get(key)) != Some(decl) {
                out.new.extend(targets_of(x, id, &decl.package));
            }
        }
        for (name, items) in &manifest.features {
            if before.and_then(|b| b.features.get(name)) != Some(items) {
                let keys = named_by(manifest, name)?;
                out.new.extend(targets_of_keys(x, id, manifest, &keys));
            }
        }
        let dir = dir_of(path);
        let joined = new
            .members
            .difference(&old.members)
            .any(|e| is_member(e, dir))
            || old
                .exclude
                .difference(&new.exclude)
                .any(|e| is_excluded(e, dir));
        if joined {
            out.new.extend(all(x, id));
        }
    }

    for (path, (id, manifest)) in &old.by_path {
        let after = new.by_path.get(path).map(|(_, m)| m);
        for (key, decl) in &manifest.deps {
            let mut was = decl.clone();
            was.req = None;
            let is = after.and_then(|a| a.deps.get(key)).map(|d| {
                let mut d = d.clone();
                d.req = None;
                d
            });
            if is != Some(was) {
                out.gone.extend(targets_of(base, id, &decl.package));
            }
        }
        for (name, items) in &manifest.features {
            if after.and_then(|a| a.features.get(name)) != Some(items) {
                let keys = named_by(manifest, name)?;
                out.gone.extend(targets_of_keys(base, id, manifest, &keys));
            }
        }
        let dir = dir_of(path);
        let left = old
            .members
            .difference(&new.members)
            .any(|e| is_member(e, dir))
            || new
                .exclude
                .difference(&old.exclude)
                .any(|e| is_excluded(e, dir));
        if left {
            out.gone.extend(all(base, id));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const REG: &str = "registry+https://github.com/rust-lang/crates.io-index";

    fn id(name: &str, version: &str) -> Id {
        Id {
            name: name.into(),
            version: version.parse().unwrap(),
            source: (name != "app").then(|| REG.to_string()),
        }
    }

    fn lock(packages: &[(&Id, &[&Id])]) -> Lock {
        Lock {
            version: 3,
            packages: packages
                .iter()
                .map(|(i, edges)| {
                    let package = Package {
                        checksum: None,
                        edges: edges.iter().map(|e| (*e).clone()).collect(),
                    };
                    ((*i).clone(), package)
                })
                .collect(),
        }
    }

    const NONE: &M1 = &M1 {
        low: BTreeSet::new(),
        high: Vec::new(),
    };

    /// Where the other branch changed an entry under the same id, the merged
    /// entry must keep every dependency of this branch's.
    #[test]
    fn a_changed_entry_must_keep_every_dependency_of_the_asking_branch() {
        let (a, b, c) = (id("a", "1.0.0"), id("b", "1.0.0"), id("c", "1.0.0"));
        let base = lock(&[(&b, &[]), (&c, &[])]);
        let x = lock(&[(&a, &[&b]), (&b, &[&c]), (&c, &[])]);
        let s = lock(&[(&b, &[]), (&c, &[])]);
        // `b` is as base has it on the other branch: nothing to compare.
        let same = lock(&[(&b, &[]), (&c, &[])]);
        let starts = BTreeSet::from([a.clone()]);
        let x_base = lock(&[(&b, &[&c]), (&c, &[])]);
        let kept = lock(&[(&a, &[&b]), (&b, &[&c]), (&c, &[])]);
        let lost = lock(&[(&a, &[&b]), (&b, &[]), (&c, &[])]);
        let run = |base: &Lock, s: &Lock, merged: &Lock| {
            let merged: BTreeMap<&Id, &Package> = merged.packages.iter().collect();
            newly_asked(base, &x, s, &merged, NONE, &Clone::clone, &starts).map(|m| m.id)
        };
        assert_eq!(run(&base, &same, &lost), None);
        // The other branch changed `b` from base's `b -> c` to no dependency.
        assert_eq!(run(&x_base, &s, &kept), None);
        assert_eq!(run(&x_base, &s, &lost), Some(b.clone()));
    }

    #[test]
    fn a_withdrawn_request_looks_for_a_gained_edge_on_the_other_branch_only() {
        let (a, b) = (id("a", "1.0.0"), id("b", "1.0.0"));
        let base = lock(&[(&a, &[]), (&b, &[])]);
        let gained = lock(&[(&a, &[&b]), (&b, &[])]);
        let starts = BTreeSet::from([a.clone()]);
        let run = |x: &Lock, s: &Lock| withdrawn(&base, x, s, NONE, &starts).map(|m| m.id);
        assert_eq!(run(&base, &base), None);
        assert_eq!(run(&base, &gained), Some(a.clone()));
        // Both branches have the edge.
        assert_eq!(run(&gained, &gained), None);
    }

    #[test]
    fn a_crate_m1_settles_does_not_count_as_moved() {
        let (old, new) = (id("a", "1.0.0"), id("a", "1.0.1"));
        let base = lock(&[(&old, &[])]);
        let x = lock(&[]);
        let s = lock(&[(&new, &[])]);
        let starts = BTreeSet::from([old.clone()]);
        assert!(withdrawn(&base, &x, &s, NONE, &starts).is_some());
        let settled = M1 {
            low: BTreeSet::new(),
            high: vec![new.clone()],
        };
        assert_eq!(withdrawn(&base, &x, &s, &settled, &starts), None);
    }

    fn manifest(text: &str) -> Manifest {
        let head = "[package]\nname = \"app\"\n";
        parse(&format!("{head}{text}"), "", None).unwrap()
    }

    #[test]
    fn a_feature_names_the_dependencies_of_its_items_and_local_features() {
        let m = manifest(
            "[dependencies]\n\
             a = \"1\"\n\
             b = \"1\"\n\
             c = { version = \"1\", optional = true }\n\
             d = { version = \"1\", optional = true }\n\
             e = \"1\"\n\
             [features]\n\
             top = [\"mid\", \"d\"]\n\
             mid = [\"a/x\", \"b?/y\", \"dep:c\", \"top\"]\n\
             gone = [\"missing\"]\n",
        );
        let keys: Vec<String> = named_by(&m, "top").unwrap().into_iter().collect();
        assert_eq!(keys, ["a", "b", "c", "d"]);
        assert!(matches!(named_by(&m, "gone"), Err(Fail::Manifests(_))));
    }

    #[test]
    fn member_and_exclude_entries_name_directories() {
        assert!(is_member("crates/a", "crates/a"));
        assert!(is_member("crates/*", "crates/a"));
        assert!(!is_member("crates/*", "crates/a/b"));
        assert!(!is_member("crates/a", "crates/ab"));
        assert!(is_excluded("crates/a", "crates/a"));
        assert!(is_excluded("crates", "crates/a"));
        assert!(!is_excluded("crates/a", "crates/ab"));
    }
}
