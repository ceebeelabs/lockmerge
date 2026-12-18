//! What the sides changed in packages that exist in base, before the per-key
//! pass: the both-sides-bumped crates M1 may keep, and the one-sided version
//! moves and dependency changes that rules D, F, B1 and C must prove
//! (`docs/formats/cargo-lock.md` section 4.2).

use crate::codes::{self, B1, C, D, F};
use crate::index;
use crate::manifest::Source;
use crate::model::{Id, compat_class};
use crate::parse::role_name;
use crate::retarget;
use crate::rules::{CrateKey, crate_label, crate_source, join, refusal, versions_by_crate};
use crate::shared::{Fail, Group, ROLES, Shared, admits, names, path_dependents, targets};
use crate::sources::{self, SourceMove};
use lockmerge_core::{Context, Proof, ReasonCode, Refusal, Role};
use semver::Version;
use std::collections::{BTreeMap, BTreeSet};

/// A refusal for a manifest rule that failed: R14 when the manifests could not
/// be read, `code` when they were read and show the rule does not hold.
pub(crate) fn from_fail(
    code: ReasonCode,
    subject: String,
    fail: &Fail,
    mut facts: Vec<(&'static str, String)>,
) -> Refusal {
    let code = match fail {
        Fail::Manifests(_) => codes::R14,
        Fail::Rule(_) => code,
    };
    facts.push(("detail", fail.text().to_string()));
    Refusal::new(code, vec![subject], facts)
}

fn ids_by_crate(m: &crate::model::Lock) -> BTreeMap<CrateKey<'_>, BTreeSet<&Id>> {
    let mut out: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
    for id in m.packages.keys() {
        out.entry((id.name.as_str(), crate_source(id)))
            .or_default()
            .insert(id);
    }
    out
}

/// A path package's merged manifest declares `name` only with requirements
/// that `version` satisfies.
pub fn requirement(
    sh: &Shared,
    cx: &Context<'_>,
    package: &Id,
    name: &str,
    version: &Version,
) -> Result<(), Fail> {
    let found = sh.found(cx)?;
    if found.superseded.contains(package) {
        // A path package a branch moved to another version: the new id is a
        // dependent of its own, if it still depends on the crate.
        return Ok(());
    }
    let Some((_, manifest)) = found.packages.get(package) else {
        return Err(Fail::Manifests(format!("no manifest for {package}")));
    };
    let decls: Vec<_> = manifest.decls_of(name).collect();
    if decls.is_empty() {
        return Err(Fail::Manifests(format!(
            "the manifest of {package} does not declare {name}"
        )));
    }
    for d in decls {
        if d.source != Source::Registry {
            return Err(Fail::Manifests(format!(
                "{name} is not a registry dependency of {package}"
            )));
        }
        match &d.req {
            Some(req) if admits(req, version) => {}
            Some(req) => {
                return Err(Fail::Rule(format!(
                    "{package} requires {name} {req}, which {version} does not satisfy"
                )));
            }
            None => return Err(Fail::Manifests(format!("{name} has no requirement"))),
        }
    }
    Ok(())
}

/// A path package's dependents each declare the moved path package `new` as a
/// path dependency at its directory, with a `version` requirement (if any)
/// that its new version satisfies (ADR 0018).
fn path_requirement(sh: &Shared, cx: &Context<'_>, package: &Id, new: &Id) -> Result<(), Fail> {
    let found = sh.found(cx)?;
    if found.superseded.contains(package) {
        return Ok(());
    }
    let Some((_, manifest)) = found.packages.get(package) else {
        return Err(Fail::Manifests(format!("no manifest for {package}")));
    };
    let Some((new_path, _)) = found.packages.get(new) else {
        return Err(Fail::Manifests(format!("no manifest for {new}")));
    };
    let decls: Vec<_> = manifest.decls_of(&new.name).collect();
    if decls.is_empty() {
        return Err(Fail::Manifests(format!(
            "the manifest of {package} does not declare {}",
            new.name
        )));
    }
    for d in decls {
        match &d.source {
            Source::Path(dir) if *dir == crate::manifest::dir_of(new_path) => {}
            _ => {
                return Err(Fail::Manifests(format!(
                    "{} is not a path dependency of {package} at the directory of {new}",
                    new.name
                )));
            }
        }
        if let Some(req) = &d.req
            && !admits(req, &new.version)
        {
            return Err(Fail::Rule(format!(
                "{package} requires {} {req}, which {} does not satisfy",
                new.name, new.version
            )));
        }
    }
    Ok(())
}

/// R3 or a group for every crate both sides bumped to different versions.
pub fn groups(sh: &Shared, cx: &Context<'_>) -> Result<(), Refusal> {
    match groups_all(sh, cx).into_iter().next() {
        Some(r) => Err(r),
        None => Ok(()),
    }
}

/// Every R3 refusal, in the order [`groups`] meets them.
pub fn groups_all(sh: &Shared, cx: &Context<'_>) -> Vec<Refusal> {
    let mut refusals = Vec::new();
    let [base, ours, theirs] = &sh.models;
    let (vb, vo, vt) = (
        versions_by_crate(base),
        versions_by_crate(ours),
        versions_by_crate(theirs),
    );
    for (key, before) in &vb {
        let (Some(o), Some(t)) = (vo.get(key), vt.get(key)) else {
            continue;
        };
        let removed_o: BTreeSet<_> = before.difference(o).collect();
        let removed_t: BTreeSet<_> = before.difference(t).collect();
        let added_o: BTreeSet<_> = o.difference(before).collect();
        let added_t: BTreeSet<_> = t.difference(before).collect();
        if removed_o.is_disjoint(&removed_t)
            || added_o.is_empty()
            || added_t.is_empty()
            || added_o == added_t
        {
            continue;
        }
        match group_for(sh, cx, key) {
            Ok(g) => sh.groups.borrow_mut().push(g),
            Err(fail) => {
                refusals.push(refusal(
                    codes::R3,
                    crate_label(key),
                    vec![
                        ("ours", join(&added_o)),
                        ("theirs", join(&added_t)),
                        ("detail", fail.text().to_string()),
                    ],
                ));
            }
        }
    }
    refusals
}

fn crate_ids<'a>(m: &'a crate::model::Lock, key: &CrateKey<'_>) -> Vec<&'a Id> {
    m.packages
        .keys()
        .filter(|id| id.name == key.0 && crate_source(id) == key.1)
        .collect()
}

/// M1: both sides bumped the registry crate `key` to different versions of one
/// compatibility class. Conditions a, b and e and the dependency carry F.
fn group_for(sh: &Shared, cx: &Context<'_>, key: &CrateKey<'_>) -> Result<Group, Fail> {
    let rule = |s: &str| Fail::Rule(s.to_string());
    let (b, o, t) = (
        crate_ids(&sh.models[0], key),
        crate_ids(&sh.models[1], key),
        crate_ids(&sh.models[2], key),
    );
    let ([b], [o], [t]) = (b.as_slice(), o.as_slice(), t.as_slice()) else {
        return Err(rule("a side has several versions of the crate"));
    };
    let (b, o, t) = (*b, *o, *t);
    if !(b.is_registry() && o.is_registry() && t.is_registry()) {
        return Err(rule("not a registry crate"));
    }
    let class = compat_class(&b.version);
    if compat_class(&o.version) != class || compat_class(&t.version) != class {
        return Err(rule("the versions are in different compatibility classes"));
    }
    if [b, o, t].iter().any(|i| !i.version.pre.is_empty()) {
        return Err(rule("a version is a prerelease"));
    }
    let (high, low, high_role) = if o.version > t.version {
        (o, t, Role::Ours)
    } else {
        (t, o, Role::Theirs)
    };
    if high.version <= b.version {
        return Err(rule("the higher version is not above the base version"));
    }
    let kids: BTreeSet<&Id> = [b, o, t].into_iter().collect();

    // a: every path package with an edge into the crate declares a
    // requirement the higher version satisfies.
    for p in path_dependents(&sh.models, &kids) {
        requirement(sh, cx, p, &high.name, &high.version)?;
    }

    // b: every registry or git package with an edge into the crate is in the
    // higher side with the same checksum and its edge there at the higher id.
    let high_model = sh.model(high_role);
    for role in [Role::Ours, Role::Theirs] {
        for (x, xp) in &sh.model(role).packages {
            if x.is_path() || !xp.edges.iter().any(|e| kids.contains(e)) {
                continue;
            }
            let Some(hp) = high_model.packages.get(x) else {
                return Err(Fail::Rule(format!("{x} is not in the side with {high}")));
            };
            let into: BTreeSet<&Id> = hp.edges.iter().filter(|e| kids.contains(*e)).collect();
            if hp.checksum != xp.checksum || into != BTreeSet::from([high]) {
                return Err(Fail::Rule(format!("{x} does not depend on {high} there")));
            }
        }
    }
    // The dependents the two sides share differ only in their edges into the
    // crate, so taking the higher side's loses nothing. Any other package is
    // left to the per-id rules (ADR 0027), within the limit below.
    let rest = |edges: &BTreeSet<Id>| -> BTreeSet<Id> {
        edges
            .iter()
            .filter(|e| !kids.contains(*e))
            .cloned()
            .collect()
    };
    let mut others_differ = false;
    for (x, xo) in &sh.models[1].packages {
        if let Some(xt) = sh.models[2].packages.get(x)
            && !x.is_path()
            && rest(&xo.edges) != rest(&xt.edges)
        {
            if xo.edges.iter().chain(&xt.edges).any(|e| e == o || e == t) {
                return Err(Fail::Rule(format!(
                    "{x} differs in more than {}",
                    high.name
                )));
            }
            others_differ = true;
        }
    }
    // A feature request of one branch is resolved only against its own
    // versions (ADR 0030). So when other packages differ, the lower side may
    // change nothing that the higher side did not resolve too: every registry
    // and git package merged is then as the higher side has it. Nor may it
    // withdraw what the higher side still has, since the higher side's
    // packages were resolved with that request (ADR 0031).
    if others_differ {
        let low_role = if high_role == Role::Ours {
            Role::Theirs
        } else {
            Role::Ours
        };
        let to_high = |edges: &BTreeSet<Id>| -> BTreeSet<Id> {
            edges
                .iter()
                .map(|e| if kids.contains(e) { high } else { e }.clone())
                .collect()
        };
        for (x, xl) in &sh.model(low_role).packages {
            if x.is_path() || x == low || sh.models[0].packages.get(x) == Some(xl) {
                continue;
            }
            let same = high_model.packages.get(x).is_some_and(|xh| {
                xh.checksum == xl.checksum && to_high(&xh.edges) == to_high(&xl.edges)
            });
            if !same {
                return Err(Fail::Rule(format!(
                    "other packages differ between the branches, and the side without {high} changed {x}"
                )));
            }
        }
        // What the lower side removed: packages, and the dependencies of path
        // packages.
        let low_model = sh.model(low_role);
        for (x, base) in &sh.models[0].packages {
            if x == b {
                continue;
            }
            let kept = high_model.packages.get(x);
            let withdrawn = match low_model.packages.get(x) {
                None => kept.is_some(),
                Some(xl) if x.is_path() => kept.is_some_and(|xh| {
                    let (had, has) = (to_high(&base.edges), to_high(&xl.edges));
                    had.difference(&has).any(|e| to_high(&xh.edges).contains(e))
                }),
                Some(_) => false,
            };
            if withdrawn {
                return Err(Fail::Rule(format!(
                    "other packages differ between the branches, and the side without {high} removed {x} or a dependency of it"
                )));
            }
        }
    }

    // F: the higher entry keeps every dependency name any entry has, unless
    // the higher version's index entry cannot produce it (ADR 0027).
    let mut wanted: BTreeSet<&str> = BTreeSet::new();
    for (m, id) in [(0, b), (1, o), (2, t)] {
        wanted.extend(names(&sh.models[m].packages[id].edges));
    }
    let have = names(&high_model.packages[high].edges);
    let dropped: BTreeSet<&str> = wanted.difference(&have).copied().collect();
    if let Some(missing) = dropped.first() {
        let sum = high_model.packages[high].checksum.as_deref();
        never_listed(cx, high, sum, &dropped).map_err(|why| {
            Fail::Rule(format!(
                "{high} lacks the dependency {missing} that another version has: {why}"
            ))
        })?;
    }

    // e: the merged manifests request the features the higher side was
    // resolved with.
    sh.covers(high_role, cx)?;
    // A removed declaration can leave the lockfile as it was (ADR 0031).
    if others_differ {
        sh.keeps_declarations(high_role, cx)?;
    }
    Ok(Group {
        low: low.clone(),
        high: high.clone(),
    })
}

fn is_group(sh: &Shared, key: &CrateKey<'_>) -> bool {
    sh.groups
        .borrow()
        .iter()
        .any(|g| g.high.name == key.0 && crate_source(&g.high) == key.1)
}

/// Checks every change a side made to a package of base that no other rule
/// settles. Version moves need D, F, B1 and C. A dependency a package gained
/// or, for a path package, lost needs C. A registry or git package that lost a
/// dependency fails F. Anything else that moved is refused (R14).
pub fn moves(sh: &Shared, cx: &Context<'_>, proofs: &mut Vec<Proof>) -> Result<(), Refusal> {
    // Whatever refuses without reading a manifest refuses first, on either
    // branch, so that the reason does not depend on which branch is ours.
    check(
        sh,
        cx,
        &mut Vec::new(),
        false,
        &mut Sink {
            list: None,
            cut_short: false,
        },
    )?;
    check(
        sh,
        cx,
        proofs,
        true,
        &mut Sink {
            list: None,
            cut_short: false,
        },
    )
}

/// Where [`check`] puts a refusal: nowhere, which makes it stop at the first
/// (the merge), or a list, which lets it go on to the next (the diagnosis).
struct Sink<'a> {
    list: Option<&'a mut Vec<Refusal>>,
    /// Set when a move refused: its later checks (D, F, B1, C) did not run,
    /// so other refusals of that move may be hidden.
    cut_short: bool,
}

impl Sink<'_> {
    /// `Err` stops the check, so a merge ends here; a diagnosis records it.
    fn fail(&mut self, r: Refusal) -> Result<(), Refusal> {
        match &mut self.list {
            Some(list) => {
                list.push(r);
                Ok(())
            }
            None => Err(r),
        }
    }

    fn take(&mut self, r: Result<(), Refusal>) -> Result<(), Refusal> {
        r.or_else(|e| self.fail(e))
    }

    /// Like [`Sink::take`] for a move, whose checks stop at their first
    /// refusal: the checks after it are not run.
    fn take_move(&mut self, r: Result<(), Refusal>) -> Result<(), Refusal> {
        self.cut_short |= r.is_err();
        self.take(r)
    }
}

/// Every refusal of [`moves`], for the diagnosis: the checks that need no
/// manifest first, then all of them, without repeating a refusal. A change
/// that refused is still counted as explained, so that it is not reported a
/// second time as an unexplained dependency change.
///
/// The second value is true when a move refused before its later checks ran,
/// so that its list may be incomplete.
pub fn moves_all(sh: &Shared, cx: &Context<'_>) -> (Vec<Refusal>, bool) {
    let mut found: Vec<Refusal> = Vec::new();
    let mut cut_short = false;
    for manifests in [false, true] {
        let mut pass = Vec::new();
        // A sink never returns an error.
        let mut sink = Sink {
            list: Some(&mut pass),
            cut_short: false,
        };
        let _ = check(sh, cx, &mut Vec::new(), manifests, &mut sink);
        cut_short |= sink.cut_short;
        for r in pass {
            if !found.contains(&r) {
                found.push(r);
            }
        }
    }
    (found, cut_short)
}

/// One pass over both branches. Without `manifests` it skips the steps that
/// read them.
fn check(
    sh: &Shared,
    cx: &Context<'_>,
    proofs: &mut Vec<Proof>,
    manifests: bool,
    sink: &mut Sink<'_>,
) -> Result<(), Refusal> {
    let base = &sh.models[0];
    let vb = ids_by_crate(base);
    let source_moves = sh.source_moves.borrow().clone();
    for i in [1usize, 2] {
        let role = ROLES[i];
        let (side, other) = (&sh.models[i], &sh.models[3 - i]);
        let (vs, vj) = (ids_by_crate(side), ids_by_crate(other));
        let mut explained: Vec<(&Id, &Id)> = Vec::new();
        for m in source_moves.iter().filter(|m| m.role == role) {
            sink.take_move(source_move(sh, cx, proofs, manifests, m))?;
            explained.push((&m.from, &m.to));
        }
        for (key, before) in &vb {
            let Some(after) = vs.get(key) else { continue };
            let removed: Vec<&Id> = before.difference(after).copied().collect();
            let added: Vec<&Id> = after.difference(before).copied().collect();
            let source_moved = source_moves
                .iter()
                .any(|m| m.role == role && removed == [&m.from] && added == [&m.to]);
            if removed.is_empty() || added.is_empty() || is_group(sh, key) || source_moved {
                continue;
            }
            let other_after = vj.get(key);
            if other_after != Some(before) {
                if other_after == Some(after) {
                    continue;
                }
                sink.fail(refusal(
                    codes::R14,
                    crate_label(key),
                    vec![
                        ("branch", role_name(role).to_string()),
                        ("before", join(before.iter().map(|i| &i.version))),
                        ("after", join(after.iter().map(|i| &i.version))),
                    ],
                ))?;
                continue;
            }
            sink.take_move(one_sided_move(
                sh, cx, proofs, manifests, role, &removed, &added,
            ))?;
            explained.push((removed[0], added[0]));
        }
        dependency_changes(sh, cx, proofs, manifests, role, &explained, sink)?;
    }
    Ok(())
}

/// A registry crate moved from `removed` to `added` on `role`'s side while the
/// other side left the crate alone.
fn one_sided_move(
    sh: &Shared,
    cx: &Context<'_>,
    proofs: &mut Vec<Proof>,
    manifests: bool,
    role: Role,
    removed: &[&Id],
    added: &[&Id],
) -> Result<(), Refusal> {
    let side_name = role_name(role);
    let facts = |b: &Id, n: &Id| {
        vec![
            ("branch", side_name.to_string()),
            ("from", b.version.to_string()),
            ("to", n.version.to_string()),
        ]
    };
    let ([b], [n]) = (removed, added) else {
        return Err(refusal(
            codes::R14,
            removed[0].name.clone(),
            vec![
                ("branch", side_name.to_string()),
                ("detail", "several versions of the crate changed".into()),
            ],
        ));
    };
    let (b, n) = (*b, *n);
    let path = b.is_path() && n.is_path();
    if !(path || (b.is_registry() && n.is_registry())) {
        return Err(refusal(
            codes::R14,
            b.name.clone(),
            vec![
                ("branch", side_name.to_string()),
                (
                    "detail",
                    "only moves of registry and path crates are read; the version of a git crate comes from another repository at the locked commit, which is not read".into(),
                ),
            ],
        ));
    }
    let subject = b.name.clone();

    // D: no downgrade.
    if n.version < b.version {
        return Err(Refusal::new(codes::DOWNGRADE, vec![subject], facts(b, n)));
    }
    if manifests {
        proofs.push(cx.proof(D, facts(b, n)));
    }

    // F: the new entry keeps every dependency name of the old one, unless the
    // new version of a registry crate never lists it (ADRs 0024 and 0027).
    // The other branch left the old version in place, and must not have changed
    // what it depends on: that change (a feature enabled there) would be lost.
    let other_entry = sh.models[if role == Role::Ours { 2 } else { 1 }]
        .packages
        .get(b);
    if other_entry != sh.models[0].packages.get(b) {
        let mut f = facts(b, n);
        f.push((
            "detail",
            format!("the other branch changed the dependencies of {b}"),
        ));
        return Err(Refusal::new(codes::FEATURES, vec![subject], f));
    }
    if path {
        // ADR 0018: a moved path package keeps every dependency target, except
        // that a target which is itself a moved path package or a crate both
        // branches bumped (M1) maps to its new id. A changed target, or a
        // dependency gained, is not proven against the merged manifest.
        let moves = sh.path_moves(role);
        let map = |e: &Id| {
            let e = moves.iter().find(|(o, _)| o == e).map_or(e, |(_, n)| n);
            sh.normalized(&BTreeSet::from([e.clone()]))
                .into_iter()
                .next()
                .unwrap_or_else(|| e.clone())
        };
        let old: BTreeSet<Id> = sh.models[0].packages[b].edges.iter().map(map).collect();
        let new: BTreeSet<Id> = sh.model(role).packages[n]
            .edges
            .iter()
            .map(|e| {
                sh.normalized(&BTreeSet::from([e.clone()]))
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| e.clone())
            })
            .collect();
        if old != new {
            let mut f = facts(b, n);
            f.push((
                "detail",
                format!("{n} depends on other targets than {b} did"),
            ));
            return Err(Refusal::new(codes::R14, vec![subject], f));
        }
    }
    let have = names(&sh.model(role).packages[n].edges);
    let wanted = names(&sh.models[0].packages[b].edges);
    let dropped: BTreeSet<&str> = wanted.difference(&have).copied().collect();
    if let Some(missing) = dropped.first() {
        let proven = if path {
            Err("a path package has no index entry".to_string())
        } else {
            let sum = sh.model(role).packages[n].checksum.as_deref();
            never_listed(cx, n, sum, &dropped)
        };
        if let Err(why) = proven {
            let mut f = facts(b, n);
            f.push(("detail", format!("{n} lacks the dependency {missing}")));
            f.push(("index", why));
            return Err(Refusal::new(codes::FEATURES, vec![subject], f));
        }
    }
    if manifests {
        let mut f = facts(b, n);
        if !dropped.is_empty() {
            let list: Vec<&str> = dropped.iter().copied().collect();
            f.push(("never listed", list.join(", ")));
        }
        proofs.push(cx.proof(F, f));
    }
    if !manifests {
        return Ok(());
    }

    // B1: every path package with an edge into the crate still declares a
    // requirement the new version satisfies.
    let ids: BTreeSet<&Id> = [b, n].into_iter().collect();
    if path {
        // The version of a path package is what its merged manifest declares:
        // that manifest is the one of `n` and no manifest declares `b` (ADR
        // 0018). The merged manifest is where the branch's move came from.
        let found = sh
            .found(cx)
            .map_err(|f| from_fail(codes::R14, subject.clone(), &f, facts(b, n)))?;
        if !found.packages.contains_key(n) || !found.superseded.contains(b) {
            return Err(refusal(
                codes::R14,
                subject,
                vec![
                    ("branch", side_name.to_string()),
                    (
                        "detail",
                        format!("the merged manifest does not declare exactly {n}"),
                    ),
                ],
            ));
        }
    }
    for p in path_dependents(&sh.models, &ids) {
        if path {
            path_requirement(sh, cx, p, n)
        } else {
            requirement(sh, cx, p, &n.name, &n.version)
        }
        .map_err(|f| from_fail(codes::REQUIREMENT, subject.clone(), &f, facts(b, n)))?;
    }
    proofs.push(cx.proof(B1, facts(b, n)));

    coverage(sh, cx, proofs, role, &ids, &subject, &facts(b, n))
}

/// C: the dependents of a moved crate (`ids`, old and new) were resolved in the
/// moving side, and that side's features are the merged ones.
fn coverage(
    sh: &Shared,
    cx: &Context<'_>,
    proofs: &mut Vec<Proof>,
    role: Role,
    ids: &BTreeSet<&Id>,
    subject: &str,
    facts: &[(&'static str, String)],
) -> Result<(), Refusal> {
    let side = sh.model(role);
    let other = &sh.models[if role == Role::Ours { 2 } else { 1 }];
    for (x, xp) in &other.packages {
        if x.is_path() || !xp.edges.iter().any(|e| ids.contains(e)) {
            continue;
        }
        if !side.packages.contains_key(x) && sh.models[0].packages.get(x) != Some(xp) {
            let mut f = facts.to_vec();
            f.push(("detail", format!("{x} exists only on the other branch")));
            return Err(Refusal::new(codes::FEATURES, vec![subject.to_string()], f));
        }
    }
    sh.covers(role, cx)
        .map_err(|f| from_fail(codes::FEATURES, subject.to_string(), &f, facts.to_vec()))?;
    proofs.push(cx.proof(C, facts.to_vec()));
    Ok(())
}

/// F's exception (ADRs 0024 and 0027): the index entry of the registry package
/// `id`, as locked, lists none of the `dropped` crates other than for
/// development, so no feature selection can need them. The reason if the cache
/// does not prove it.
fn never_listed(
    cx: &Context<'_>,
    id: &Id,
    checksum: Option<&str>,
    dropped: &BTreeSet<&str>,
) -> Result<(), String> {
    let Some(cache) = cx.index else {
        return Err("the registry index cache is not available".into());
    };
    let Some(sum) = checksum else {
        return Err("it has no checksum to match an index entry against".into());
    };
    let Some(path) = index::entry_path(&id.name) else {
        return Err("the cache file of its name is not pinned".into());
    };
    let files = cache.files(&path);
    index::never_lists(&files, &id.name, &id.version.to_string(), sum, dropped)
}

/// A source change on one branch (R12, ADR 0023): the pair and the other
/// branch's side of it are proven already, so F, B1 and C remain, as for a
/// version change.
fn source_move(
    sh: &Shared,
    cx: &Context<'_>,
    proofs: &mut Vec<Proof>,
    manifests: bool,
    m: &SourceMove,
) -> Result<(), Refusal> {
    let (b, n) = (&m.from, &m.to);
    let subject = b.name.clone();
    let facts = vec![
        ("branch", role_name(m.role).to_string()),
        ("from", b.to_string()),
        ("to", n.to_string()),
    ];
    // F: the new entry keeps every dependency name of the old one. The
    // exception of ADR 0024 is for version bumps only.
    let have = names(&sh.model(m.role).packages[n].edges);
    let wanted = names(&sh.models[0].packages[b].edges);
    if let Some(missing) = wanted.difference(&have).next() {
        let mut f = facts;
        f.push(("detail", format!("{n} lacks the dependency {missing}")));
        return Err(Refusal::new(codes::FEATURES, vec![subject], f));
    }
    if !manifests {
        return Ok(());
    }
    proofs.push(cx.proof(F, facts.clone()));
    sources::declared(sh, cx, m, &facts)?;
    proofs.push(cx.proof(B1, facts.clone()));
    let ids: BTreeSet<&Id> = [b, n].into_iter().collect();
    coverage(sh, cx, proofs, m.role, &ids, &subject, &facts)
}

/// A package of base that `role`'s side changed while the other side left it
/// alone: a dependency target that moved, a dependency name lost or gained.
fn dependency_changes(
    sh: &Shared,
    cx: &Context<'_>,
    proofs: &mut Vec<Proof>,
    manifests: bool,
    role: Role,
    explained: &[(&Id, &Id)],
    sink: &mut Sink<'_>,
) -> Result<(), Refusal> {
    let i = if role == Role::Ours { 1 } else { 2 };
    let (side, other) = (&sh.models[i], &sh.models[3 - i]);
    let mut needs_cover = None;
    for (id, before) in &sh.models[0].packages {
        let Some(after) = side.packages.get(id) else {
            continue;
        };
        if other.packages.get(id) != Some(before) || after.edges == before.edges {
            continue;
        }
        let all: BTreeSet<&str> = before
            .edges
            .iter()
            .chain(&after.edges)
            .map(|e| e.name.as_str())
            .collect();
        for name in all {
            let (b, a) = (targets(&before.edges, name), targets(&after.edges, name));
            let detail = |why: &str| {
                vec![
                    ("branch", role_name(role).to_string()),
                    ("dependency", name.to_string()),
                    ("before", join(&b)),
                    ("after", join(&a)),
                    ("detail", why.to_string()),
                ]
            };
            if !b.is_empty() && !a.is_empty() && a != b {
                // A move of one target onto another is explained when the
                // crate's own move was checked above. Any other change of
                // target (onto a version that already existed, say) needs
                // that no feature selection can affect it (ADR 0029).
                let gone: BTreeSet<&Id> = b.difference(&a).copied().collect();
                let new: BTreeSet<&Id> = a.difference(&b).copied().collect();
                let ok = explained
                    .iter()
                    .any(|(o, n)| gone == BTreeSet::from([*o]) && new == BTreeSet::from([*n]));
                if !ok {
                    match retarget::prove(sh, cx, role, id, name) {
                        Ok(r) => {
                            sh.retargets.borrow_mut().insert(r);
                        }
                        Err(why) => {
                            let mut facts =
                                detail("the target changed without a version move of the crate");
                            facts.push(("retarget", why));
                            sink.fail(Refusal::new(codes::R14, vec![id.to_string()], facts))?;
                        }
                    }
                }
            } else if !b.is_empty() && a.is_empty() {
                if !id.is_path() {
                    // F: features decide a registry package's dependencies, and
                    // the manifests of the other branch may still enable them.
                    sink.fail(Refusal::new(
                        codes::FEATURES,
                        vec![id.to_string()],
                        detail("a dependency that the unchanged branch still has is dropped"),
                    ))?;
                } else {
                    needs_cover = Some(id);
                }
            } else if b.is_empty() && !a.is_empty() {
                needs_cover = Some(id);
            }
        }
    }
    if let (Some(id), true) = (needs_cover, manifests) {
        let covered = sh.covers(role, cx).map_err(|f| {
            from_fail(
                codes::FEATURES,
                id.to_string(),
                &f,
                vec![("branch", role_name(role).to_string())],
            )
        });
        sink.take(covered)?;
        proofs.push(cx.proof(C, vec![("branch", role_name(role).to_string())]));
    }
    Ok(())
}
