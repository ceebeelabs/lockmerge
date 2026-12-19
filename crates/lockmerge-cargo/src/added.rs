//! A crate one branch added to the workspace (ADR 0037,
//! `docs/formats/cargo-lock.md` section 4.5). Its manifest is read from the
//! adding branch only when the crate cannot interact with the other branch:
//! anything not proven here makes the merged manifests unread (R14). The
//! comparisons of `crate::find` then accept, for the other branch, the new
//! `members` entry and plain path declarations of the crate.

use crate::find::{Found, Side, manifest_path, read_side};
use crate::index::Description;
use crate::inert::{default_is_inert, describe};
use crate::manifest::{Decl, Manifest, Source, Unread, dir_of};
use crate::model::{Id, Lock, Package};
use crate::requests::named_by;
use crate::shared::admits;
use lockmerge_core::{Context, Role};
use std::collections::{BTreeMap, BTreeSet};

fn refuse<T>(why: String) -> Result<T, Unread> {
    Err(Unread(why))
}

/// The conditions of ADR 0037 for every added manifest of `found`. `models`
/// are the lockfiles of base, ours and theirs.
pub(crate) fn check(found: &Found, models: &[Lock; 3], cx: &Context<'_>) -> Result<(), Unread> {
    if found.added.is_empty() {
        return Ok(());
    }
    let [base, ours, theirs] = models;
    let root_path = manifest_path(&found.root_dir)?;
    if found.added.contains_key(&root_path) {
        return refuse(format!("{root_path}: an added workspace root is not read"));
    }
    let sides = [
        read_side(found, Role::Base, cx)?,
        read_side(found, Role::Ours, cx)?,
        read_side(found, Role::Theirs, cx)?,
    ];
    workspace_lists(found, &sides, &root_path)?;
    for (path, adder) in &found.added {
        let (mine, other, own) = match adder {
            Role::Ours => (ours, theirs, &sides[1]),
            Role::Theirs => (theirs, ours, &sides[2]),
            Role::Base => return refuse(format!("{path}: added by base")),
        };
        let Some((id, (_, merged))) = found
            .packages
            .iter()
            .find(|(id, (p, _))| p == path && mine.packages.contains_key(*id))
        else {
            return refuse(format!(
                "{path} is added, but the adding branch's lockfile does not have its package"
            ));
        };
        for lock in [base, other] {
            if lock.packages.keys().any(|i| i.name == id.name) {
                return refuse(format!(
                    "{path} is added, but {} is also in base's or the other branch's lockfile",
                    id.name
                ));
            }
        }
        if !own
            .manifests
            .get(path)
            .is_some_and(|m| reads_alike(m, merged))
        {
            return refuse(format!(
                "{path} is added and the merged workspace changes what it inherits"
            ));
        }
        inert(found, path, id, merged, mine, other, cx)?;
    }
    Ok(())
}

/// A new glob and an `exclude` change stay refused: they can change the
/// membership of more than the added crate.
fn workspace_lists(found: &Found, sides: &[Side; 3], root_path: &str) -> Result<(), Unread> {
    let lists = |m: &Manifest| -> (BTreeSet<String>, BTreeSet<String>) {
        let ws = m.workspace.as_ref();
        (
            ws.into_iter().flat_map(|w| w.members.clone()).collect(),
            ws.into_iter().flat_map(|w| w.exclude.clone()).collect(),
        )
    };
    let Some((globs, exclude)) = sides[0].manifests.get(root_path).map(lists) else {
        return refuse(format!("{root_path} is not in base's manifests"));
    };
    let others = sides[1..].iter().filter_map(|s| s.manifests.get(root_path));
    for m in others.chain([&found.root]) {
        let (members, excluded) = lists(m);
        if excluded != exclude {
            return refuse(format!(
                "a crate is added and the workspace `exclude` of {root_path} changes"
            ));
        }
        if let Some(e) = members
            .iter()
            .find(|e| e.contains('*') && !globs.contains(*e))
        {
            return refuse(format!(
                "a crate is added with the new workspace glob {e:?}"
            ));
        }
    }
    Ok(())
}

/// Whether the added manifest reads the same under the adding branch's
/// workspace and the merged one, requirements included.
fn reads_alike(a: &Manifest, b: &Manifest) -> bool {
    a.name == b.name
        && a.version == b.version
        && a.deps == b.deps
        && a.features == b.features
        && a.edition == b.edition
        && a.resolver == b.resolver
        && a.links == b.links
}

/// Condition 3: every declaration of the added manifest names a package the
/// other branch does not lock, or is a plain declaration of one both branches
/// lock alike whose default features are inert; no `[features]` entry names a
/// dependency the other branch locks.
fn inert(
    found: &Found,
    path: &str,
    id: &Id,
    manifest: &Manifest,
    mine: &Lock,
    other: &Lock,
    cx: &Context<'_>,
) -> Result<(), Unread> {
    let locked = |d: &Decl| other.packages.keys().any(|i| i.name == d.package);
    let edges = &mine.packages[id].edges;
    for (key, decl) in &manifest.deps {
        let what = format!("{path} is added and its declaration of {}", key.2);
        let targets: Vec<&Id> = edges
            .iter()
            .filter(|e| e.name == decl.package)
            .filter(|e| decl.req.as_deref().is_none_or(|r| admits(r, &e.version)))
            .collect();
        if targets.is_empty() {
            return refuse(format!("{what} resolves to no dependency of {id}"));
        }
        if !locked(decl) {
            continue;
        }
        if !decl.is_plain() {
            return refuse(format!(
                "{what} selects features of a package the other branch locks"
            ));
        }
        for t in targets {
            let both = mine.packages.get(t).zip(other.packages.get(t));
            let Some((package, _)) = both.filter(|(a, b)| a == b) else {
                return refuse(format!("{what}: {t} is not the same in both lockfiles"));
            };
            default_requests_nothing(found, decl, t, package, cx)
                .map_err(|why| Unread(format!("{what}: {why}")))?;
        }
    }
    for feature in manifest.features.keys() {
        let keys =
            named_by(manifest, feature).map_err(|f| Unread(format!("{path}: {}", f.text())))?;
        let named = manifest
            .deps
            .iter()
            .find(|(k, d)| keys.contains(&k.2) && locked(d));
        if let Some((k, _)) = named {
            return refuse(format!(
                "{path} is added and its feature {feature} names {}, which the other branch locks",
                k.2
            ));
        }
    }
    Ok(())
}

/// The package `t` has no `default` feature, or an inert one (ADR 0025
/// condition 4, for path packages from their merged manifest).
fn default_requests_nothing(
    found: &Found,
    decl: &Decl,
    t: &Id,
    package: &Package,
    cx: &Context<'_>,
) -> Result<(), String> {
    let description = match &decl.source {
        Source::Registry if t.is_registry() => describe(cx, t, package)?,
        Source::Path(dir) if t.is_path() => {
            let Some((_, m)) = found
                .packages
                .get(t)
                .filter(|(path, _)| dir_of(path) == dir)
            else {
                return Err(format!("{t} is not at the declared path"));
            };
            if m.deps.iter().any(|(k, d)| k.2 == "default" && d.optional) {
                return Err(format!("{t} has an optional dependency named default"));
            }
            Description {
                links: None,
                features: m.features.clone().into_iter().collect(),
                features2: BTreeMap::new(),
                dependencies: Vec::new(),
            }
        }
        _ => return Err(format!("{t} is not a registry or path dependency")),
    };
    if default_is_inert(&description) {
        Ok(())
    } else {
        Err(format!("the default features of {t} are not inert"))
    }
}
