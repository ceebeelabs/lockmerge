//! Envelope checks, the verdict on conflicts the engine's base rules do not
//! settle, and validation of the merged set.

use crate::codes::{self, E1, V2, V3, V4, V5, V6};
use crate::higher;
use crate::index::{self, IndexLookup};
use crate::inert;
use crate::model::{Id, Lock, Package, compat_class};
use crate::moves;
use crate::parse::role_name;
use crate::requests;
use crate::shared::{ROLES, Shared};
use crate::sources;
use lockmerge_core::{
    Context, Draft, EnvelopeDiagnosis, Findings, IndexCache, Proof, Refusal, Role,
};
use semver::Version;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn refusal(
    code: lockmerge_core::ReasonCode,
    subject: String,
    facts: Vec<(&'static str, String)>,
) -> Refusal {
    Refusal::new(code, vec![subject], facts)
}

/// What must agree across the three inputs. Checked in a fixed order: version
/// (R1), checksums (R2), source changes (R12), prerelease changes (R11),
/// versions both sides bumped (M1, else R3), changes one side made to existing
/// packages (D, F, B1, C, else R14), compatible versions each side added (M5,
/// which refuses nothing here), crates only each side added (R15), and the sort
/// order of ties (V5).
pub fn envelope(models: [&Lock; 3], sh: &Shared, cx: &Context<'_>) -> Result<Vec<Proof>, Refusal> {
    let version = models[0].version;
    versions(&models)?;
    checksums(&models)?;
    sources::check(sh)?;
    prereleases(&models)?;
    let mut proofs = vec![cx.proof(E1, vec![("version", version.to_string())])];
    moves::groups(sh, cx)?;
    moves::moves(sh, cx, &mut proofs)?;
    higher::find(sh, cx);
    different_additions(&models, sh, cx)?;
    tie_order(&models, sh)?;
    Ok(proofs)
}

/// R1: the three inputs have one version.
fn versions(models: &[&Lock; 3]) -> Result<(), Refusal> {
    let version = models[0].version;
    if let Some(i) = (1..3).find(|&i| models[i].version != version) {
        return Err(refusal(
            codes::R1,
            "Cargo.lock".into(),
            vec![
                ("base", format!("version {version}")),
                (
                    role_name(ROLES[i]),
                    format!("version {}", models[i].version),
                ),
            ],
        ));
    }
    Ok(())
}

/// The checks of [`envelope`] for the diagnosis only (it never produces a
/// merge): the same checks in the same order, each recording its refusals
/// instead of stopping. What a check needs from an earlier one is respected:
/// after a version refusal nothing else is meaningful (the writer is chosen by
/// the version), the one-sided changes need the source moves and the groups,
/// the added-crate proof needs the groups, the tie order needs the source
/// moves, and the per-key decisions need the groups. Each check that is
/// skipped is named in `not_run`.
pub fn diagnose(models: [&Lock; 3], sh: &Shared, cx: &Context<'_>) -> EnvelopeDiagnosis {
    let mut d = EnvelopeDiagnosis {
        refusals: Vec::new(),
        not_run: Vec::new(),
        keys_ready: false,
    };
    if let Err(r) = versions(&models) {
        d.refusals.push(r);
        d.not_run.extend(
            [
                "the checksum, source, prerelease and group checks (R2, R12, R11, R3)",
                "the one-sided change checks (D, F, B1, C)",
                "the added-crate check (R15)",
                "the tie order (UNWRITABLE)",
                "the conflict decisions",
            ]
            .map(String::from),
        );
        return d;
    }
    d.refusals.extend(checksums(&models).err());
    let sources = sources::check_all(sh);
    let sources_ok = sources.is_empty();
    d.refusals.extend(sources);
    d.refusals.extend(prereleases(&models).err());
    let groups = moves::groups_all(sh, cx);
    let groups_ok = groups.is_empty();
    d.refusals.extend(groups);
    if sources_ok && groups_ok {
        let (found, cut_short) = moves::moves_all(sh, cx);
        d.refusals.extend(found);
        if cut_short {
            d.not_run.push(
                "the checks after the first refusal of a one-sided move (D, F, B1, C)".to_string(),
            );
        }
    } else {
        d.not_run
            .push("the one-sided change checks (D, F, B1, C)".to_string());
    }
    if groups_ok {
        higher::find(sh, cx);
        d.refusals
            .extend(different_additions(&models, sh, cx).err());
    } else {
        d.not_run.push("the added-crate check (R15)".to_string());
    }
    if sources_ok {
        d.refusals.extend(tie_order(&models, sh).err());
    } else {
        d.not_run.push("the tie order (UNWRITABLE)".to_string());
    }
    d.keys_ready = groups_ok;
    if !groups_ok {
        d.not_run.push("the conflict decisions".to_string());
    }
    d
}

/// R2: an id that appears in several inputs has one checksum.
fn checksums(models: &[&Lock; 3]) -> Result<(), Refusal> {
    let ids: BTreeSet<&Id> = models.iter().flat_map(|m| m.packages.keys()).collect();
    for id in ids {
        let seen: Vec<(Role, &Option<String>)> = ROLES
            .iter()
            .zip(models)
            .filter_map(|(r, m)| m.packages.get(id).map(|p| (*r, &p.checksum)))
            .collect();
        if seen.windows(2).any(|w| w[0].1 != w[1].1) {
            let facts = seen
                .iter()
                .map(|(r, c)| (role_name(*r), c.as_deref().unwrap_or("none").to_string()))
                .collect();
            return Err(refusal(codes::R2, id.to_string(), facts));
        }
    }
    Ok(())
}

/// A source without the precise git commit (`#<commit>`), so that an update of
/// a git dependency, which changes the commit and maybe the version, is seen as
/// a move of one crate. Full sources stay in the ids.
pub(crate) fn crate_source(id: &Id) -> Option<String> {
    id.source
        .as_deref()
        .map(|s| s.split_once('#').map_or(s, |(head, _)| head).to_string())
}

pub(crate) type CrateKey<'a> = (&'a str, Option<String>);

/// The versions of each (name, source without commit) in one input.
pub(crate) fn versions_by_crate(m: &Lock) -> BTreeMap<CrateKey<'_>, BTreeSet<&Version>> {
    let mut out: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
    for id in m.packages.keys() {
        out.entry((id.name.as_str(), crate_source(id)))
            .or_default()
            .insert(&id.version);
    }
    out
}

pub(crate) fn crate_label(key: &CrateKey<'_>) -> String {
    match &key.1 {
        Some(s) => format!("{} ({s})", key.0),
        None => key.0.to_string(),
    }
}

/// R11: a side replaced a version of a crate by one that differs from it in
/// being a prerelease. The pairing of removed to added versions is not known,
/// so any such pair refuses.
fn prereleases(models: &[&Lock; 3]) -> Result<(), Refusal> {
    let base = versions_by_crate(models[0]);
    for i in [1, 2] {
        let side = versions_by_crate(models[i]);
        for (key, before) in &base {
            let Some(after) = side.get(key) else { continue };
            let removed = before.difference(after);
            let added: Vec<_> = after.difference(before).collect();
            for r in removed {
                if let Some(a) = added.iter().find(|a| a.pre.is_empty() != r.pre.is_empty()) {
                    return Err(refusal(
                        codes::R11,
                        crate_label(key),
                        vec![
                            ("from", r.to_string()),
                            (role_name(ROLES[i]), a.to_string()),
                        ],
                    ));
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn join<T: std::fmt::Display>(items: impl IntoIterator<Item = T>) -> String {
    items
        .into_iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

/// R15's trigger: ours added an id that theirs lacks and base lacks, and
/// theirs added a different one. Two crates that were never resolved together
/// may declare the same native `links` library. A git package among them
/// refuses here: `links` of a git source cannot be read. Otherwise this reads
/// the index entries of the added registry ids, passes over the added path ids
/// (ADR 0034) and sets `links_proof`: `validate` proves the `links` of the
/// merged set (V6). Ids both sides added are not affected, and neither is the
/// lower version of a crate both sides bumped (M1) or added (M5), which the
/// merge drops and so never puts beside anything.
fn different_additions(models: &[&Lock; 3], sh: &Shared, cx: &Context<'_>) -> Result<(), Refusal> {
    let mut dropped: Vec<Id> = sh.groups.borrow().iter().map(|g| g.low.clone()).collect();
    dropped.extend(sh.kept.borrow().iter().map(|k| k.low.clone()));
    let only = |a: &Lock, b: &Lock, base: &Lock| -> Vec<Id> {
        a.packages
            .keys()
            .filter(|id| {
                !b.packages.contains_key(id)
                    && !base.packages.contains_key(id)
                    && !dropped.contains(id)
            })
            .cloned()
            .collect()
    };
    let ours = only(models[1], models[2], models[0]);
    let theirs = only(models[2], models[1], models[0]);
    if ours.is_empty() || theirs.is_empty() {
        return Ok(());
    }
    let show = |ids: &[Id]| join(ids);
    let mut facts = vec![("ours", show(&ours)), ("theirs", show(&theirs))];
    if let Some(id) = ours
        .iter()
        .chain(&theirs)
        .find(|id| !id.is_registry() && !id.is_path())
    {
        facts.push((
            "detail",
            format!("{id} is not a registry package, so its `links` cannot be read from the index"),
        ));
        return Err(Refusal::new(
            codes::R15,
            ours.iter()
                .chain(&theirs)
                .map(|id| id.to_string())
                .collect(),
            facts,
        ));
    }
    // The entries of the added registry ids come first, as decision 15 says,
    // so that a missing cache refuses before the later steps. The full proof
    // over the merged set is V6.
    let fail = |id: &Id, why: String| {
        Refusal::new(
            codes::R15,
            vec![id.to_string()],
            vec![
                ("ours", show(&ours)),
                ("theirs", show(&theirs)),
                ("detail", why),
            ],
        )
    };
    let Some(cache) = cx.index else {
        let id = &ours[0];
        return Err(fail(id, "the registry index cache is not available".into()));
    };
    for (id, side) in ours
        .iter()
        .map(|i| (i, 1))
        .chain(theirs.iter().map(|i| (i, 2)))
        .filter(|(i, _)| i.is_registry())
    {
        let sum = models[side].packages[id].checksum.as_deref();
        registry_links(id, sum, cache).map_err(|why| fail(id, why))?;
    }
    sh.links_proof.set(true);
    Ok(())
}

/// The `links` of a registry package from the index cache: `Ok(None)` if its
/// entry matches name, version and checksum and has none.
fn registry_links(
    id: &Id,
    checksum: Option<&str>,
    cache: &dyn IndexCache,
) -> Result<Option<String>, String> {
    let Some(sum) = checksum else {
        return Err("it has no checksum to match an index entry against".into());
    };
    let Some(path) = index::entry_path(&id.name) else {
        return Err("the cache file of its name is not pinned".into());
    };
    match index::lookup(&cache.files(&path), &id.name, &id.version.to_string(), sum) {
        IndexLookup::Found { links } => Ok(links),
        IndexLookup::Unavailable(why) => Err(why),
    }
}

/// A git id that both ours and theirs hold (ADR 0020).
fn held_by_both(id: &Id, sh: &Shared) -> bool {
    !id.is_registry()
        && !id.is_path()
        && sh.model(Role::Ours).packages.contains_key(id)
        && sh.model(Role::Theirs).packages.contains_key(id)
}

/// V6: the native-links proof over the merged set, from the registry index
/// cache and the merged manifests of the path packages. Every package must
/// give its `links` (or the absence of one) and no value may repeat. A git
/// source, a registry package without a matching index entry and a path
/// package whose manifest is not read all refuse, and so does an absent cache.
/// A git id both ours and theirs hold is not read (ADR 0020).
fn native_links(
    items: &[(&Id, &Package)],
    sh: &Shared,
    cx: &Context<'_>,
) -> Result<Vec<(&'static str, String)>, Refusal> {
    let all = || {
        items
            .iter()
            .map(|(id, _)| id.to_string())
            .collect::<Vec<_>>()
    };
    let fail = |subjects: Vec<String>, detail: String| {
        Refusal::new(codes::R15, subjects, vec![("detail", detail)])
    };
    let Some(cache) = cx.index else {
        return Err(fail(
            all(),
            "the registry index cache is not available".into(),
        ));
    };
    let mut owners: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut registry = 0;
    for (id, pkg) in items {
        let links = if id.is_registry() {
            registry += 1;
            registry_links(id, pkg.checksum.as_deref(), cache)
                .map_err(|why| fail(vec![id.to_string()], why))?
        } else if id.is_path() {
            let manifest = sh
                .found(cx)
                .map_err(|f| fail(vec![id.to_string()], f.text().to_string()))?
                .packages
                .get(*id)
                .map(|(_, m)| m);
            match manifest {
                Some(m) => m.links.clone(),
                None => {
                    return Err(fail(
                        vec![id.to_string()],
                        "its manifest was not found".into(),
                    ));
                }
            }
        } else if held_by_both(id, sh) {
            // ADR 0020: each side's resolution held it with all its other
            // packages, so it cannot collide with an id only one side added.
            continue;
        } else {
            return Err(fail(
                vec![id.to_string()],
                "a git source: its `links` cannot be read".into(),
            ));
        };
        if let Some(l) = links {
            owners.entry(l).or_default().push(id.to_string());
        }
    }
    if let Some((value, ids)) = owners.iter().find(|(_, ids)| ids.len() > 1) {
        return Err(fail(
            ids.clone(),
            format!("they share the native library `{value}`"),
        ));
    }
    Ok(vec![
        ("registry packages", registry.to_string()),
        ("links", join(owners.keys())),
    ])
}

/// V5, ties: Cargo sorts ids by name, version, then source, and how it orders
/// two sources of one name and version is not verified. Two such ids may be
/// written only if some input contains both, in the order this crate writes
/// (an input that is not in that order is refused at parse time). The two ids
/// of a one-sided source change are never written together: the merged set
/// drops the old one.
fn tie_order(models: &[&Lock; 3], sh: &Shared) -> Result<(), Refusal> {
    let ids: BTreeSet<&Id> = models.iter().flat_map(|m| m.packages.keys()).collect();
    let ids: Vec<&Id> = ids.into_iter().collect();
    for pair in ids.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let moved = sh
            .source_moves
            .borrow()
            .iter()
            .any(|m| (&m.from, &m.to) == (a, b) || (&m.from, &m.to) == (b, a));
        if a.name == b.name
            && a.version == b.version
            && !moved
            && !models
                .iter()
                .any(|m| m.packages.contains_key(a) && m.packages.contains_key(b))
        {
            return Err(refusal(
                codes::UNWRITABLE,
                format!("{} {}", a.name, a.version),
                vec![("detail", "no input shows the order of its sources".into())],
            ));
        }
    }
    Ok(())
}

/// V2 to V5 on the merged set. Every check runs, so the report lists them all.
pub fn validate(draft: &Draft<Id, Package>, sh: &Shared, cx: &Context<'_>) -> Findings {
    let mut f = Findings::default();
    let items: Vec<(&Id, &Package)> = draft.iter().collect();

    // R5: a package removed on one side and changed on the other that M3 did
    // not prune is still there, so something still points at it.
    for id in sh.pending.borrow().iter() {
        if draft.contains_key(id) {
            f.refusals.push(refusal(
                codes::R5,
                id.to_string(),
                vec![("detail", "a package still depends on it".into())],
            ));
        }
    }

    // ADR 0029: both targets of a retarget stay in the merged set.
    for r in sh.retargets.borrow().iter() {
        if let Some(gone) = [&r.from, &r.to]
            .into_iter()
            .find(|t| !draft.contains_key(t))
        {
            f.refusals.push(refusal(
                codes::R14,
                r.package.to_string(),
                vec![(
                    "detail",
                    format!("its target changed and {gone} is not in the merged set"),
                )],
            ));
        }
    }

    // ADR 0025: a feature comparison deferred its refusal to this proof. It
    // comes first among the refusals, as the comparison's own would have.
    if sh.inert_wanted.get()
        && let Err(why) = inert::prove(draft, sh, cx)
    {
        f.refusals.push(refusal(
            codes::FEATURES,
            "the merged manifests".into(),
            vec![("detail", why)],
        ));
    }

    // ADR 0030, on the merged set. It runs before the M4 proof, since it may
    // be the first to read the manifests.
    let met = requests::check(draft, sh, cx);

    // M4: a manifest the rules read had a text conflict read as two insertions.
    if !sh.kept_both().is_empty() {
        f.proofs.push(cx.proof(codes::M4, Vec::new()));
    }

    // V2: every edge resolves to a package of the merged set.
    let dangling: Vec<Refusal> = items
        .iter()
        .flat_map(|(id, p)| {
            p.edges
                .iter()
                .filter(|e| !draft.contains_key(e))
                .map(|e| refusal(codes::R4, id.to_string(), vec![("edge", e.to_string())]))
        })
        .collect();
    if dangling.is_empty() {
        f.proofs.push(cx.proof(V2, Vec::new()));
    }
    f.refusals.extend(dangling);

    // V3: reachability from the path packages.
    let unreachable = unreachable(&items);
    if unreachable.is_empty() {
        f.proofs.push(cx.proof(V3, Vec::new()));
    }
    f.refusals.extend(
        unreachable
            .into_iter()
            .map(|id| refusal(codes::R7, id.to_string(), Vec::new())),
    );

    // V4: no two semver-compatible registry versions of one crate.
    // Name, source and compatibility class.
    type ClassKey<'a> = (&'a str, &'a str, (u64, u64, u64));
    let mut classes: BTreeMap<ClassKey<'_>, &Id> = BTreeMap::new();
    let mut clashes = Vec::new();
    for (id, _) in &items {
        if let (true, Some(source)) = (id.is_registry(), id.source.as_deref())
            && let Some(other) = classes.insert((&id.name, source, compat_class(&id.version)), id)
        {
            let mut facts = vec![
                ("a", other.version.to_string()),
                ("b", id.version.to_string()),
            ];
            let key = (
                id.name.clone(),
                source.to_string(),
                compat_class(&id.version),
            );
            if let Some(why) = sh.unkept.borrow().get(&key) {
                facts.push(("detail", why.clone()));
            }
            clashes.push(refusal(codes::R8, id.name.clone(), facts));
        }
    }
    if clashes.is_empty() {
        f.proofs.push(cx.proof(V4, Vec::new()));
    }
    f.refusals.extend(clashes);

    // M5's last condition, on the merged set: the version it dropped is not in
    // it any more, so a failure is reported here.
    if let Err(why) = higher::nothing_new(draft, sh, cx) {
        f.refusals
            .extend(sh.kept.borrow().iter().map(|k| k.refusal(why.clone())));
    }

    // V6: the native links of the merged set, when each side added different
    // packages.
    if sh.links_proof.get() {
        match native_links(&items, sh, cx) {
            Ok(facts) => f.proofs.push(cx.proof(V6, facts)),
            Err(r) => f.refusals.push(r),
        }
    }

    // V5: the set can be written, and every edge resolves back to its target.
    // The version number does not change whether the set can be written.
    if crate::write::render(3, &items).is_some() {
        f.proofs.push(cx.proof(V5, Vec::new()));
    } else {
        f.refusals.push(Refusal::new(
            codes::UNWRITABLE,
            vec!["Cargo.lock".into()],
            Vec::new(),
        ));
    }

    // Only a merged set that is otherwise valid is reported against ADR 0030.
    if f.refusals.is_empty() {
        f.refusals.extend(met);
    }
    f
}

/// Non-path packages no path package reaches, through edges that exist.
fn unreachable<'a>(items: &[(&'a Id, &Package)]) -> Vec<&'a Id> {
    let by_id: BTreeMap<&Id, &Package> = items.iter().copied().collect();
    let mut seen: BTreeSet<&Id> = BTreeSet::new();
    let mut stack: Vec<&Id> = items
        .iter()
        .filter(|(id, _)| id.is_path())
        .map(|(id, _)| *id)
        .collect();
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        if let Some(p) = by_id.get(id) {
            stack.extend(p.edges.iter().filter(|e| by_id.contains_key(e)));
        }
    }
    items
        .iter()
        .map(|(id, _)| *id)
        .filter(|id| !seen.contains(id))
        .collect()
}
