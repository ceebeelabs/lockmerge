//! A new declaration of a locked crate with inert requests (ADR 0025,
//! `docs/formats/cargo-lock.md` section 4.2, "Feature comparisons").
//!
//! The feature comparisons of rules C, M1 e and M2 refuse a plain declaration
//! that one branch added when the crate is in the other branch's lockfile with
//! a different entry. They defer that refusal to [`prove`], which runs on the
//! merged set: with one branch taken as A and the other as S, A's resolution
//! must be kept whole, everything else must be a closed addition of S, S's
//! manifests must add only plain declarations, and each added declaration must
//! be a closed addition or request nothing.

use crate::find::Found;
use crate::index::{self, Description};
use crate::manifest::{Decl, DepKey, Manifest, Selection, Source};
use crate::model::{Id, Package};
use crate::parse::role_name;
use crate::shared::{Shared, admits};
use lockmerge_core::{Context, Draft, Role};
use std::collections::{BTreeMap, BTreeSet};

fn other(role: Role) -> Role {
    match role {
        Role::Ours => Role::Theirs,
        _ => Role::Ours,
    }
}

/// Whether the merged set is proven under ADR 0025 for one choice of A, or why
/// not for each.
pub(crate) fn prove(
    draft: &Draft<Id, Package>,
    sh: &Shared,
    cx: &Context<'_>,
) -> Result<(), String> {
    let mut why = Vec::new();
    for a in [Role::Ours, Role::Theirs] {
        match prove_with(draft, sh, cx, a) {
            Ok(()) => return Ok(()),
            Err(e) => why.push(format!("with {} as A: {e}", role_name(a))),
        }
    }
    Err(format!(
        "a new declaration of a crate the other branch locked differently is not proven inert; {}",
        why.join("; ")
    ))
}

fn prove_with(
    draft: &Draft<Id, Package>,
    sh: &Shared,
    cx: &Context<'_>,
    a: Role,
) -> Result<(), String> {
    let s = other(a);
    let text = |f: crate::shared::Fail| f.text().to_string();
    let found = sh.found(cx).map_err(text)?;
    let a_side = sh.side(a, cx).map_err(text)?;
    let s_side = sh.side(s, cx).map_err(text)?;
    let base_side = sh.side(Role::Base, cx).map_err(text)?;
    let (base, a_lock, s_lock) = (sh.model(Role::Base), sh.model(a), sh.model(s));

    // Condition 3: the manifests add only plain registry declarations.
    let added = added_declarations(found, a_side, s_side, base_side)?;

    // Condition 1: A's resolution is kept whole.
    let mut extra: BTreeMap<&Id, BTreeSet<&Id>> = BTreeMap::new();
    for (id, p) in &a_lock.packages {
        let Some(q) = draft.get(id) else {
            return Err(format!("{id} of A is not in the merged set"));
        };
        if q.checksum != p.checksum {
            return Err(format!("{id} has another checksum than in A"));
        }
        if id.is_path() {
            if !p.edges.is_subset(&q.edges) {
                return Err(format!("{id} lacks a dependency that A has"));
            }
            let more: BTreeSet<&Id> = q.edges.difference(&p.edges).collect();
            if !more.is_empty() {
                extra.insert(id, more);
            }
        } else if q.edges != p.edges {
            return Err(format!("{id} has other dependencies than in A"));
        }
    }

    // Condition 2: everything else is a closed addition of S.
    for (id, p) in draft.iter() {
        if a_lock.packages.contains_key(id) {
            continue;
        }
        if !id.is_registry() {
            return Err(format!("{id} is not a registry package"));
        }
        if base.packages.contains_key(id) {
            return Err(format!("{id} is in base and not in A"));
        }
        if s_lock.packages.get(id) != Some(p) {
            return Err(format!("{id} is not as S has it"));
        }
        if let Some(e) = p.edges.iter().find(|e| a_lock.packages.contains_key(*e)) {
            return Err(format!("{id} depends on {e}, which A holds"));
        }
        if let Some(e) = p.edges.iter().find(|e| !draft.contains_key(*e)) {
            return Err(format!(
                "{id} depends on {e}, which is not in the merged set"
            ));
        }
    }

    // Condition 4: each added declaration is a closed addition or an inert
    // request, and each edge a path package gained comes from one.
    for (id, (path, merged)) in &found.packages {
        let Some(package) = draft.get(id) else {
            continue;
        };
        let own = extra.remove(id).unwrap_or_default();
        let mut explained: BTreeSet<&Id> = BTreeSet::new();
        for key in added.get(path).into_iter().flatten() {
            let decl = &merged.deps[key];
            let Some(req) = decl.req.as_deref() else {
                return Err(format!(
                    "the declaration of {} in {path} has no version requirement",
                    key.2
                ));
            };
            let targets: Vec<&Id> = package
                .edges
                .iter()
                .filter(|e| e.name == decl.package && e.is_registry() && admits(req, &e.version))
                .collect();
            if targets.is_empty() {
                return Err(format!(
                    "{id} has no dependency that the new declaration of {} in {path} resolves to",
                    key.2
                ));
            }
            for t in targets {
                if !a_lock.packages.contains_key(t) {
                    explained.insert(t);
                    continue;
                }
                inert_request(sh, cx, t)?;
                // An edge A already has needs no explanation.
                explained.insert(t);
            }
        }
        if let Some(e) = own.iter().find(|e| !explained.contains(**e)) {
            return Err(format!(
                "{id} gains the dependency {e}, which no added declaration explains"
            ));
        }
    }
    if let Some((id, _)) = extra.into_iter().next() {
        return Err(format!(
            "{id} gains a dependency and its manifest is not read"
        ));
    }
    Ok(())
}

/// The declarations of the merged manifests that A's lack, by manifest path,
/// after checking that nothing else differs: the same `[features]`, members,
/// resolver, edition and declarations as A, and each added declaration plain,
/// from the registry, added by S and named by no `[features]` entry.
fn added_declarations(
    found: &Found,
    a: &crate::find::Side,
    s: &crate::find::Side,
    base: &crate::find::Side,
) -> Result<BTreeMap<String, Vec<DepKey>>, String> {
    let mut manifests: BTreeMap<String, &Manifest> = BTreeMap::new();
    let root = crate::find::manifest_path(&found.root_dir).map_err(|e| e.0)?;
    manifests.insert(root, &found.root);
    for (path, m) in found.packages.values() {
        manifests.insert(path.clone(), m);
    }
    let mut out: BTreeMap<String, Vec<DepKey>> = BTreeMap::new();
    for (path, merged) in &manifests {
        let read = |side: &crate::find::Side| {
            side.manifests
                .get(path)
                .map(Manifest::selection)
                .ok_or_else(|| format!("{path} is not in a branch's manifests"))
        };
        let (own, theirs, first): (Selection, Selection, Selection) =
            (read(a)?, read(s)?, read(base)?);
        let sel = merged.selection();
        if sel.features != own.features {
            return Err(format!("{path}: the [features] table differs from A's"));
        }
        if sel.members != own.members {
            return Err(format!(
                "{path}: the workspace members or exclude differ from A's"
            ));
        }
        if sel.resolver != own.resolver || sel.edition != own.edition {
            return Err(format!("{path}: the resolver or edition differs from A's"));
        }
        if let Some(k) = own
            .decls
            .keys()
            .find(|k| sel.decls.get(*k) != own.decls.get(*k))
        {
            return Err(format!(
                "the declaration of {} in {path} is removed or changed from A's",
                k.2
            ));
        }
        for (k, decl) in &sel.decls {
            if own.decls.contains_key(k) {
                continue;
            }
            if !(decl.is_plain() && decl.source == Source::Registry) {
                return Err(format!("the new declaration of {} in {path} selects", k.2));
            }
            if first.decls.contains_key(k) || theirs.decls.get(k) != Some(decl) {
                return Err(format!(
                    "the declaration of {} in {path} was not added by the other branch",
                    k.2
                ));
            }
            if names_in_features(&sel.features, k, decl) {
                return Err(format!(
                    "a [features] entry of {path} names the new declaration of {}",
                    k.2
                ));
            }
            out.entry(path.clone()).or_default().push(k.clone());
        }
    }
    Ok(out)
}

/// Whether a `[features]` item names the dependency: `dep`, `dep:dep`,
/// `dep/feature` or `dep?/feature`, by the key it is written under or by its
/// crate name.
fn names_in_features(features: &BTreeMap<String, Vec<String>>, key: &DepKey, decl: &Decl) -> bool {
    features.values().flatten().any(|item| {
        let item = item.strip_prefix("dep:").unwrap_or(item);
        let head = item.split('/').next().unwrap_or(item);
        let head = head.strip_suffix('?').unwrap_or(head);
        head == key.2 || head == decl.package
    })
}

/// The package `t`, which A and S hold alike, requests nothing of what a plain
/// declaration activates: its index entry has no `default` feature or an inert
/// one.
fn inert_request(sh: &Shared, cx: &Context<'_>, t: &Id) -> Result<(), String> {
    let (ours, theirs) = (sh.model(Role::Ours), sh.model(Role::Theirs));
    let (Some(o), Some(th)) = (ours.packages.get(t), theirs.packages.get(t)) else {
        return Err(format!("{t} is in the merged set from one branch only"));
    };
    if o != th {
        return Err(format!("{t} is not the same package in both branches"));
    }
    let description = describe(cx, t, o)?;
    if default_is_inert(&description) {
        Ok(())
    } else {
        Err(format!("the default features of {t} are not inert"))
    }
}

pub(crate) fn describe(
    cx: &Context<'_>,
    id: &Id,
    package: &Package,
) -> Result<Description, String> {
    let fail = |why: &str| Err(format!("{id}: {why}"));
    let Some(cache) = cx.index else {
        return fail("the registry index cache is not available");
    };
    let Some(sum) = package.checksum.as_deref() else {
        return fail("it has no checksum to match an index entry against");
    };
    let Some(path) = index::entry_path(&id.name) else {
        return fail("the cache file of its name is not pinned");
    };
    let files = cache.files(&path);
    index::describe(&files, &id.name, &id.version.to_string(), sum).or_else(|why| fail(&why))
}

/// There is no `default` feature, or it is inert: every item of its list is the
/// name of another inert feature of the same crate. A feature of `features2`
/// uses `dep:` or `?/`, and an item that is not a feature name is a `dep:`, a
/// feature of a dependency or the implicit feature of an optional dependency,
/// so none is inert.
pub(crate) fn default_is_inert(d: &Description) -> bool {
    fn inert(d: &Description, name: &str, path: &mut Vec<String>) -> bool {
        if d.features2.contains_key(name) || path.iter().any(|p| p == name) {
            return false;
        }
        let Some(items) = d.features.get(name) else {
            return false;
        };
        path.push(name.to_string());
        let ok = items.iter().all(|i| inert(d, i, path));
        path.pop();
        ok
    }
    if d.features2.contains_key("default") {
        return false;
    }
    !d.features.contains_key("default") || inert(d, "default", &mut Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn description(features: &[(&str, &[&str])], features2: &[(&str, &[&str])]) -> Description {
        let table = |t: &[(&str, &[&str])]| {
            t.iter()
                .map(|(k, v)| (k.to_string(), v.iter().map(|s| s.to_string()).collect()))
                .collect()
        };
        Description {
            links: None,
            features: table(features),
            features2: table(features2),
            dependencies: Vec::new(),
        }
    }

    #[test]
    fn no_default_feature_is_inert() {
        assert!(default_is_inert(&description(&[], &[])));
        assert!(default_is_inert(&description(&[("std", &[])], &[])));
    }

    #[test]
    fn a_default_naming_inert_features_is_inert() {
        let d = description(
            &[("default", &["std"]), ("std", &["alloc"]), ("alloc", &[])],
            &[],
        );
        assert!(default_is_inert(&d));
        assert!(default_is_inert(&description(&[("default", &[])], &[])));
    }

    #[test]
    fn a_default_that_reaches_a_dependency_is_not_inert() {
        // An optional dependency's implicit feature, `dep:`, a feature of a
        // dependency and a weak one.
        for item in ["opt", "dep:opt", "opt/std", "opt?/std"] {
            let d = description(&[("default", &[item])], &[]);
            assert!(!default_is_inert(&d), "{item}");
            let d = description(&[("default", &["std"]), ("std", &[item])], &[]);
            assert!(!default_is_inert(&d), "{item} below");
            let d = description(&[("default", &["std"])], &[("std", &[item])]);
            assert!(!default_is_inert(&d), "{item} in features2");
        }
        assert!(!default_is_inert(&description(&[], &[("default", &[])])));
    }

    #[test]
    fn a_cycle_is_not_inert() {
        let d = description(&[("default", &["a"]), ("a", &["b"]), ("b", &["a"])], &[]);
        assert!(!default_is_inert(&d));
    }

    #[test]
    fn a_features_entry_names_a_dependency_in_every_form() {
        let key: DepKey = (crate::manifest::Kind::Normal, None, "serde".into());
        let decl = Decl {
            package: "serde".into(),
            req: Some("1".into()),
            source: Source::Registry,
            features: BTreeSet::new(),
            default_features: true,
            optional: false,
        };
        for item in ["serde", "dep:serde", "serde/std", "serde?/std"] {
            let f = BTreeMap::from([("x".to_string(), vec![item.to_string()])]);
            assert!(names_in_features(&f, &key, &decl), "{item}");
        }
        let f = BTreeMap::from([("x".to_string(), vec!["serde_json/std".to_string()])]);
        assert!(!names_in_features(&f, &key, &decl));
    }
}
