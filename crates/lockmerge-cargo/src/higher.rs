//! Rule M5 (ADR 0026, `docs/formats/cargo-lock.md` section 4.2): each branch
//! added one version of a compatibility class base lacks, and the two differ.
//! The higher is kept and every edge into the lower one points at it, if all of
//! the ADR's seven conditions hold. [`find`] proves the first six before the
//! per-key pass; [`nothing_new`] proves the seventh on the merged set.

use crate::codes;
use crate::index::{self, Description};
use crate::manifest::{Manifest, Source, join};
use crate::model::{CompatKey, Id, Lock, Package, compat_class};
use crate::parse::role_name;
use crate::rules::refusal;
use crate::shared::{Shared, admits};
use lockmerge_core::{Context, Draft, Refusal, Role};
use std::collections::{BTreeMap, BTreeSet};

/// One pair of versions of which the higher is kept.
#[derive(Clone, Debug)]
pub struct Kept {
    pub low: Id,
    pub high: Id,
    /// The branch that added `high`.
    from: Role,
}

impl Kept {
    fn key(&self) -> CompatKey {
        let source = self.high.source.clone().unwrap_or_default();
        (
            self.high.name.clone(),
            source,
            compat_class(&self.high.version),
        )
    }

    /// The R8 refusal of a pair that could not be proven.
    pub(crate) fn refusal(&self, why: String) -> Refusal {
        refusal(
            codes::R8,
            self.high.name.clone(),
            vec![
                ("a", self.low.version.to_string()),
                ("b", self.high.version.to_string()),
                ("detail", why),
            ],
        )
    }

    fn low_role(&self) -> Role {
        other(self.from)
    }
}

fn other(role: Role) -> Role {
    match role {
        Role::Ours => Role::Theirs,
        _ => Role::Ours,
    }
}

fn classes(lock: &Lock) -> BTreeMap<CompatKey, Vec<&Id>> {
    let mut out: BTreeMap<CompatKey, Vec<&Id>> = BTreeMap::new();
    for id in lock.packages.keys().filter(|i| i.is_registry()) {
        let source = id.source.clone().unwrap_or_default();
        out.entry((id.name.clone(), source, compat_class(&id.version)))
            .or_default()
            .push(id);
    }
    out
}

/// The pairs M5 can apply to, with conditions 1 to 6 checked: the proven ones
/// go to `sh.kept`, the reason of each other one to `sh.unkept`. It refuses
/// nothing itself; V4 refuses a pair that is not kept.
pub(crate) fn find(sh: &Shared, cx: &Context<'_>) {
    let base = classes(sh.model(Role::Base));
    let (ours, theirs) = (
        classes(sh.model(Role::Ours)),
        classes(sh.model(Role::Theirs)),
    );
    let mut unkept: BTreeMap<CompatKey, String> = BTreeMap::new();
    let mut proven: Vec<Kept> = Vec::new();
    for (key, o) in &ours {
        let Some(t) = theirs.get(key) else { continue };
        let ([o], [t]) = (o.as_slice(), t.as_slice()) else {
            continue;
        };
        if base.contains_key(key) || o == t {
            continue;
        }
        let (high, low, from) = if o.version > t.version {
            (*o, *t, Role::Ours)
        } else {
            (*t, *o, Role::Theirs)
        };
        let pair = Kept {
            low: low.clone(),
            high: high.clone(),
            from,
        };
        match releases(&pair)
            .and_then(|()| same_resolution(sh, &pair))
            .and_then(|()| dependents(sh, cx, &pair))
        {
            Ok(()) => proven.push(pair),
            Err(why) => {
                unkept.insert(key.clone(), why);
            }
        }
    }

    // Conditions 5 and 6 read every pair as re-pointed.
    *sh.kept.borrow_mut() = proven.clone();
    proven.retain(|pair| {
        let result = shared_dependents(sh, pair).and_then(|()| {
            sh.covers_strict(pair.from, cx).map_err(|f| {
                format!(
                    "the merged manifests are not proven to select what {} was resolved with: {}",
                    role_name(pair.from),
                    f.text()
                )
            })
        });
        match result {
            Ok(()) => true,
            Err(why) => {
                unkept.insert(pair.key(), why);
                false
            }
        }
    });
    // Condition 7 keeps one branch's packages whole.
    if proven.iter().any(|p| p.from != proven[0].from) {
        for pair in proven.drain(..) {
            unkept.insert(
                pair.key(),
                "the higher versions come from different branches".into(),
            );
        }
    }
    *sh.kept.borrow_mut() = proven;
    *sh.unkept.borrow_mut() = unkept;
}

/// Condition 1. The source is part of the pair's key, so it is the same.
fn releases(pair: &Kept) -> Result<(), String> {
    let (h, l) = (&pair.high.version, &pair.low.version);
    if !h.pre.is_empty() || !l.pre.is_empty() {
        return Err("a version is a prerelease".into());
    }
    if (h.major, h.minor, h.patch) == (l.major, l.minor, l.patch) {
        return Err("the versions differ only in build metadata".into());
    }
    Ok(())
}

/// Every package reachable from `edges`, with its entry.
fn below<'a>(lock: &'a Lock, edges: &'a BTreeSet<Id>) -> BTreeMap<&'a Id, Option<&'a Package>> {
    let mut out = BTreeMap::new();
    let mut stack: Vec<&Id> = edges.iter().collect();
    while let Some(id) = stack.pop() {
        let package = lock.packages.get(id);
        if out.insert(id, package).is_none() {
            stack.extend(package.into_iter().flat_map(|p| p.edges.iter()));
        }
    }
    out
}

/// Condition 2.
fn same_resolution(sh: &Shared, pair: &Kept) -> Result<(), String> {
    let (hm, lm) = (sh.model(pair.from), sh.model(pair.low_role()));
    let (h, l) = (&hm.packages[&pair.high], &lm.packages[&pair.low]);
    if h.edges != l.edges {
        return Err("the two versions have other dependencies".into());
    }
    if below(hm, &h.edges) != below(lm, &l.edges) {
        return Err("a package below the two versions differs between the branches".into());
    }
    Ok(())
}

/// The index description of the registry package `id` as `package` locks it.
fn description(cx: &Context<'_>, id: &Id, package: &Package) -> Result<Description, String> {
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

/// Conditions 3 and 4.
fn dependents(sh: &Shared, cx: &Context<'_>, pair: &Kept) -> Result<(), String> {
    let low_model = sh.model(pair.low_role());
    let found: Vec<(&Id, &Package)> = low_model
        .packages
        .iter()
        .filter(|(_, p)| p.edges.contains(&pair.low))
        .collect();
    if found.is_empty() {
        return Err(format!("nothing depends on {}", pair.low));
    }
    if let Some((id, _)) = found
        .iter()
        .find(|(id, _)| !id.is_registry() || id.source != pair.low.source)
    {
        return Err(format!(
            "{id} depends on the lower version and is not a registry package of its source"
        ));
    }

    let high = &sh.model(pair.from).packages[&pair.high];
    if description(cx, &pair.high, high)?
        != description(cx, &pair.low, &low_model.packages[&pair.low])?
    {
        return Err("the index entries of the two versions are described differently".into());
    }

    for (id, package) in found {
        let entry = description(cx, id, package)?;
        let mut listings = entry
            .dependencies
            .iter()
            .filter(|d| d.is_on(&pair.low.name))
            .peekable();
        if listings.peek().is_none() {
            return Err(format!("the index entry of {id} does not list the crate"));
        }
        if !listings.all(|d| d.registry.is_none() && admits(&d.req, &pair.high.version)) {
            return Err(format!(
                "a requirement of {id} does not admit {}",
                pair.high.version
            ));
        }
    }
    Ok(())
}

/// Condition 5.
fn shared_dependents(sh: &Shared, pair: &Kept) -> Result<(), String> {
    let high_model = sh.model(pair.from);
    for (id, p) in &sh.model(pair.low_role()).packages {
        if !p.edges.contains(&pair.low) {
            continue;
        }
        if let Some(h) = high_model.packages.get(id)
            && (h.checksum != p.checksum || sh.repointed(&p.edges) != h.edges)
        {
            return Err(format!(
                "{id} differs between the branches in more than the version"
            ));
        }
    }
    Ok(())
}

/// Condition 7, on the merged set: apart from added packages that a package of
/// the higher branch already stands for, the merged set and what its manifests
/// select are the higher branch's.
pub(crate) fn nothing_new(
    draft: &Draft<Id, Package>,
    sh: &Shared,
    cx: &Context<'_>,
) -> Result<(), String> {
    let Some(from) = sh.kept.borrow().first().map(|k| k.from) else {
        return Ok(());
    };
    let name = role_name(from);
    let (base, high) = (sh.model(Role::Base), sh.model(from));
    let added: BTreeSet<&Id> = draft
        .iter()
        .map(|(id, _)| id)
        .filter(|id| !high.packages.contains_key(*id))
        .collect();
    if let Some(d) = added
        .iter()
        .find(|d| !d.is_registry() || base.packages.contains_key(**d))
    {
        return Err(format!(
            "{d} is not in {name} and is not a registry package the other branch added"
        ));
    }

    // Every package of the higher branch, as it has it.
    for (id, p) in &high.packages {
        let kept = draft.get(id).is_some_and(|m| {
            let had = sh.repointed(&p.edges);
            m.checksum == p.checksum
                && if id.is_path() {
                    had.is_subset(&m.edges) && m.edges.difference(&had).all(|e| added.contains(e))
                } else {
                    m.edges == had
                }
        });
        if !kept {
            return Err(format!("{id} is not in the merged set as {name} has it"));
        }
    }

    if !sh.path_ids().is_empty() {
        new_declarations(draft, sh, cx, from, &added)?;
    }

    for d in &added {
        requested_by_path_packages_only(draft, sh, cx, from, d)?;
    }
    for d in &added {
        counterpart(draft, sh, cx, from, d)?;
    }
    Ok(())
}

/// The merged manifests select what the higher branch's do, except for plain
/// registry declarations of added packages.
fn new_declarations(
    draft: &Draft<Id, Package>,
    sh: &Shared,
    cx: &Context<'_>,
    from: Role,
    added: &BTreeSet<&Id>,
) -> Result<(), String> {
    let name = role_name(from);
    let text = |f: crate::shared::Fail| f.text().to_string();
    let found = sh.found(cx).map_err(text)?;
    let side = sh.side(from, cx).map_err(text)?;
    let root_path = join(&found.root_dir, "Cargo.toml").map_err(|u| u.0)?;
    let mut paths: BTreeMap<&str, (Option<&Id>, &Manifest)> = BTreeMap::new();
    paths.insert(&root_path, (None, &found.root));
    for (id, (path, manifest)) in &found.packages {
        paths.insert(path, (Some(id), manifest));
    }
    for (path, (id, merged)) in paths {
        let Some(own) = side.manifests.get(path) else {
            return Err(format!("{path} is not in the manifests of {name}"));
        };
        let (now, then) = (merged.selection(), own.selection());
        if now.features != then.features
            || now.members != then.members
            || now.resolver != then.resolver
            || now.edition != then.edition
            || then.decls.iter().any(|(k, d)| now.decls.get(k) != Some(d))
        {
            return Err(format!(
                "{path} changes what {name} selects other than by a new declaration"
            ));
        }
        for (key, decl) in &merged.deps {
            if then.decls.contains_key(key) {
                continue;
            }
            let targets: Vec<&Id> = id
                .and_then(|id| draft.get(id))
                .into_iter()
                .flat_map(|p| p.edges.iter())
                .filter(|e| e.name == decl.package)
                .collect();
            let plain = decl.is_plain() && decl.source == Source::Registry;
            let admitted = |t: &&Id| {
                added.contains(*t) && decl.req.as_deref().is_some_and(|r| admits(r, &t.version))
            };
            if !plain || targets.is_empty() || !targets.iter().all(admitted) {
                return Err(format!(
                    "{path} newly declares {}, which is not a plain declaration of an added package",
                    decl.package
                ));
            }
        }
    }
    Ok(())
}

/// Each dependent of the added package `d` is a path package that declares it
/// only in ways the higher branch's manifest does not have, which
/// [`new_declarations`] has checked to be plain.
fn requested_by_path_packages_only(
    draft: &Draft<Id, Package>,
    sh: &Shared,
    cx: &Context<'_>,
    from: Role,
    d: &Id,
) -> Result<(), String> {
    let fail = || {
        Err(format!(
            "{d} is not only declared by a path package of the other branch"
        ))
    };
    let dependents: Vec<&Id> = draft
        .iter()
        .filter(|(_, p)| p.edges.contains(d))
        .map(|(id, _)| id)
        .collect();
    if dependents.is_empty() || dependents.iter().any(|x| !x.is_path()) {
        return fail();
    }
    let text = |f: crate::shared::Fail| f.text().to_string();
    let found = sh.found(cx).map_err(text)?;
    let side = sh.side(from, cx).map_err(text)?;
    for x in dependents {
        let Some((path, merged)) = found.packages.get(x) else {
            return fail();
        };
        let Some(own) = side.manifests.get(path) else {
            return fail();
        };
        let mut declared = merged
            .deps
            .iter()
            .filter(|(_, decl)| decl.package == d.name)
            .peekable();
        if declared.peek().is_none() || declared.any(|(k, _)| own.deps.contains_key(k)) {
            return fail();
        }
    }
    Ok(())
}

/// Whether a path package of the higher branch depends on `e` and declares it,
/// in every declaration of its name, as a plain registry dependency.
fn declared_plainly(sh: &Shared, cx: &Context<'_>, from: Role, e: &Id) -> Result<bool, String> {
    let text = |f: crate::shared::Fail| f.text().to_string();
    let found = sh.found(cx).map_err(text)?;
    let side = sh.side(from, cx).map_err(text)?;
    Ok(sh.model(from).packages.iter().any(|(x, p)| {
        let manifest = found
            .packages
            .get(x)
            .and_then(|(path, _)| side.manifests.get(path));
        let Some(manifest) = manifest.filter(|_| p.edges.contains(e)) else {
            return false;
        };
        // The manifest must be the one of this package on that branch too.
        if manifest.name.as_deref() != Some(&x.name) {
            return false;
        }
        let mut declared = manifest.decls_of(&e.name).peekable();
        declared.peek().is_some()
            && declared.all(|decl| {
                decl.is_plain()
                    && decl.source == Source::Registry
                    && decl.req.as_deref().is_some_and(|r| admits(r, &e.version))
            })
    }))
}

/// The added package `d` requests nothing that some package the higher branch
/// declares plainly does not request: the same feature tables, each of `d`'s
/// dependencies listed identically, and each of its edges.
fn counterpart(
    draft: &Draft<Id, Package>,
    sh: &Shared,
    cx: &Context<'_>,
    from: Role,
    d: &Id,
) -> Result<(), String> {
    let Some(package) = draft.get(d) else {
        return Err(format!("{d} is not in the merged set"));
    };
    let wanted = description(cx, d, package)?;
    for (e, p) in &sh.model(from).packages {
        if !e.is_registry() || e.source != d.source || !declared_plainly(sh, cx, from, e)? {
            continue;
        }
        let edges = sh.repointed(&p.edges);
        if !package.edges.is_subset(&edges) {
            continue;
        }
        // An entry that is not read stands for nothing.
        let Ok(has) = description(cx, e, p) else {
            continue;
        };
        if has.features == wanted.features
            && has.features2 == wanted.features2
            && wanted
                .dependencies
                .iter()
                .all(|dep| has.dependencies.contains(dep))
        {
            return Ok(());
        }
    }
    Err(format!(
        "{d} has no counterpart: no package that {} declares plainly has its features, dependencies and edges",
        role_name(from)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lockmerge_core::testkit::FakeManifests;

    const REG: &str = "registry+https://github.com/rust-lang/crates.io-index";
    const GIT: &str = "git+https://example.com/g.git#0123456789012345678901234567890123456789";

    fn id(name: &str, version: &str, source: Option<&str>) -> Id {
        Id {
            name: name.into(),
            version: version.parse().unwrap(),
            source: source.map(str::to_string),
        }
    }

    /// Condition 4: only a registry package of the lower version's source can
    /// show in its index entry that it admits the higher version.
    #[test]
    fn a_path_or_git_dependent_of_the_lower_version_is_refused() {
        let low = id("digest", "0.11.2", Some(REG));
        let pair = Kept {
            low: low.clone(),
            high: id("digest", "0.11.3", Some(REG)),
            from: Role::Ours,
        };
        for dependent in [
            id("app", "0.1.0", None),
            id("g", "1.0.0", Some(GIT)),
            id("m", "1.0.0", Some("sparse+https://example.com/index/")),
        ] {
            let package = |edges: &[&Id]| Package {
                checksum: None,
                edges: edges.iter().map(|e| (*e).clone()).collect(),
            };
            let lock = Lock {
                version: 4,
                packages: [(dependent.clone(), package(&[&low]))].into(),
            };
            let sh = Shared::new([&lock; 3], "Cargo.lock");
            let manifests = FakeManifests::new();
            let why = dependents(&sh, &Context::new(&manifests), &pair).unwrap_err();
            assert!(why.contains("not a registry package"), "{why}");
        }
    }

    /// Condition 2: the same dependency ids with another package further down.
    #[test]
    fn a_different_package_below_the_two_versions_is_refused() {
        let [h, l] = ["1.0.1", "1.0.0"].map(|v| id("digest", v, Some(REG)));
        let (mid, leaf) = (
            id("mid", "1.0.0", Some(REG)),
            id("leaf", "1.0.0", Some(REG)),
        );
        let package = |sum: &str, edges: &[&Id]| Package {
            checksum: Some(sum.into()),
            edges: edges.iter().map(|e| (*e).clone()).collect(),
        };
        let lock = |top: &Id, leaf_sum: &str| Lock {
            version: 4,
            packages: [
                (top.clone(), package("t", &[&mid])),
                (mid.clone(), package("m", &[&leaf])),
                (leaf.clone(), package(leaf_sum, &[])),
            ]
            .into(),
        };
        let pair = Kept {
            low: l.clone(),
            high: h.clone(),
            from: Role::Ours,
        };
        let empty = Lock {
            version: 4,
            packages: BTreeMap::new(),
        };
        let check = |leaf_sum: &str| {
            let sh = Shared::new([&empty, &lock(&h, "x"), &lock(&l, leaf_sum)], "Cargo.lock");
            same_resolution(&sh, &pair)
        };
        assert_eq!(check("x"), Ok(()));
        assert!(check("y").unwrap_err().contains("below"));
    }
}
