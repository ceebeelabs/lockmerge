//! The verdicts on conflicts the engine's base rules do not settle (M1, M2 and
//! the first half of M3) and the removals after the per-key pass (M1's lower
//! version, M3), `docs/formats/cargo-lock.md` section 4.2.

use crate::codes::{self, M1, M2, M3, M5};
use crate::find::Found;
use crate::manifest::{Decl, Kind, Manifest, PatchEntry, Source, dir_of};
use crate::model::{Id, Package};
use crate::shared::{Shared, admits, names, targets};
use crate::sources::{CRATES_IO, names_source};
use lockmerge_core::{Conflict, Context, Draft, Refusal, Removal, Role, Verdict};
use std::collections::{BTreeMap, BTreeSet};

/// A conflict the base rules did not settle.
pub fn decide(sh: &Shared, cx: &Context<'_>, c: &Conflict<'_, Id, Package>) -> Verdict<Package> {
    let id = c.key;
    match (c.base, c.ours, c.theirs) {
        (Some(_), Some(changed), None) | (Some(_), None, Some(changed)) => {
            removed_and_changed(sh, cx, id, changed)
        }
        (Some(b), Some(o), Some(t)) => both_changed(sh, cx, id, b, o, t),
        _ => Verdict::NotApplicable,
    }
}

/// M3, first half: a non-path package one side removed and the other changed
/// is kept for now and pruned afterwards if nothing points at it any more. It
/// must be reachable in every input it appears in, so that a package that was
/// already orphaned is never dropped by it.
fn removed_and_changed(
    sh: &Shared,
    cx: &Context<'_>,
    id: &Id,
    changed: &Package,
) -> Verdict<Package> {
    let refuse = |why: &str| {
        Verdict::Refuse(Refusal::new(
            codes::R5,
            vec![id.to_string()],
            vec![("detail", why.to_string())],
        ))
    };
    if id.is_path() {
        return refuse("a path package cannot be dropped");
    }
    for role in [Role::Base, Role::Ours, Role::Theirs] {
        if sh.model(role).packages.contains_key(id) && !sh.reachable(role).contains(id) {
            return refuse("it is not reachable from a path package in every input");
        }
    }
    sh.pending.borrow_mut().insert(id.clone());
    Verdict::Accept(changed.clone(), cx.proof(M3, Vec::new()))
}

fn both_changed(
    sh: &Shared,
    cx: &Context<'_>,
    id: &Id,
    base: &Package,
    ours: &Package,
    theirs: &Package,
) -> Verdict<Package> {
    // M1: the two sides differ only in edges into a crate both bumped.
    let (no, nt) = (sh.normalized(&ours.edges), sh.normalized(&theirs.edges));
    if ours.checksum == theirs.checksum && no == nt {
        return Verdict::Accept(
            Package {
                checksum: ours.checksum.clone(),
                edges: no,
            },
            cx.proof(M1, vec![("package", id.to_string())]),
        );
    }
    if !id.is_path() {
        return Verdict::NotApplicable;
    }
    match m2(sh, cx, id, base, ours, theirs) {
        Ok(p) => Verdict::Accept(p, cx.proof(M2, vec![("package", id.to_string())])),
        Err(why) => Verdict::Refuse(Refusal::new(
            if why.contains(crate::find::ENTRY_DIFFERS) {
                codes::FEATURES
            } else {
                codes::R6
            },
            vec![id.to_string()],
            vec![("detail", why)],
        )),
    }
}

/// M2: both sides changed a path package's edges. The merged edge set is the
/// base's plus what each side added minus what each side removed, and must
/// agree with the merged manifest in names, requirements and paths.
fn m2(
    sh: &Shared,
    cx: &Context<'_>,
    id: &Id,
    base: &Package,
    ours: &Package,
    theirs: &Package,
) -> Result<Package, String> {
    let all: BTreeSet<&str> = names(&base.edges)
        .into_iter()
        .chain(names(&ours.edges))
        .chain(names(&theirs.edges))
        .collect();
    let mut edges: BTreeSet<Id> = BTreeSet::new();
    for name in all {
        let (b, o, t) = (
            targets(&base.edges, name),
            targets(&ours.edges, name),
            targets(&theirs.edges, name),
        );
        let chosen: BTreeSet<&Id> = if o == t || t == b {
            o
        } else if o == b {
            t
        } else {
            // Both changed this dependency's target. Only a crate both sides
            // bumped (M1) has a proven answer.
            let (no, nt) = (sh.normalized(&to_set(&o)), sh.normalized(&to_set(&t)));
            if no != nt {
                return Err(format!("both branches changed the target of {name}"));
            }
            edges.extend(no);
            continue;
        };
        edges.extend(chosen.into_iter().cloned());
    }
    // No normal or build dependency cycle: Cargo rejects them. The lockfile
    // does not say which edges are dev-dependencies; the merged manifests do
    // (ADR 0035). A cycle through `id` in the graph of both branches' edges,
    // with `id`'s edges as merged, is not proven valid, so it refuses (also
    // when an input has such a cycle).
    let found = sh.found(cx);
    if let Some(via) = cycle_through(sh, found.as_ref().ok().copied(), id, &edges) {
        return Err(format!(
            "the combined edges make a dependency cycle through {via}"
        ));
    }
    // One resolved version per name.
    let edge_names = names(&edges);
    if edge_names.len() != edges.len() {
        return Err("a dependency resolves to several versions".into());
    }

    let found = found.map_err(|f| f.text().to_string())?;
    let Some((_, manifest)) = found.packages.get(id) else {
        return Err(format!("no manifest for {id}"));
    };
    if manifest.workspace.is_some() && manifest.name.is_none() {
        return Err("the package is a virtual workspace".into());
    }
    // b and c: the declared crate names are the names of the edges. Several
    // declarations of one package must have one source (ADR 0036).
    let mut declared: BTreeMap<&str, Vec<&Decl>> = BTreeMap::new();
    for d in manifest.deps.values() {
        let same = declared.entry(d.package.as_str()).or_default();
        if same.first().is_some_and(|first| first.source != d.source) {
            return Err(format!("{} is declared with different sources", d.package));
        }
        same.push(d);
    }
    if declared.keys().copied().collect::<BTreeSet<_>>() != edge_names {
        return Err("the manifest's dependencies are not the merged edges' names".into());
    }
    // d: every edge matches every declaration of its name.
    for t in &edges {
        for &d in &declared[t.name.as_str()] {
            // Whether the edge to `t` is the same in all inputs.
            let same_edge = || {
                [base, ours, theirs]
                    .iter()
                    .all(|p| targets(&p.edges, &t.name) == BTreeSet::from([t]))
            };
            match (&t.source, &d.source) {
                (None, Source::Path(dir)) => {
                    let Some((path, _)) = found.packages.get(t) else {
                        return Err(format!("no manifest for {t}"));
                    };
                    if dir_of(path) != dir {
                        return Err(format!("{t} is not at the declared path {dir}"));
                    }
                    if let Some(req) = &d.req
                        && !admits(req, &t.version)
                    {
                        return Err(format!("{t} does not satisfy {req}"));
                    }
                }
                (Some(src), Source::Git { .. }) if src.starts_with("git+") => {
                    if let Some(req) = &d.req
                        && !admits(req, &t.version)
                    {
                        return Err(format!("{t} does not satisfy {req}"));
                    }
                    if !same_edge() {
                        return Err(format!(
                            "the git dependency {} is not the same in all inputs",
                            t.name
                        ));
                    }
                }
                (Some(src), Source::Registry) if CRATES_IO.contains(&src.as_str()) => {
                    match &d.req {
                        Some(req) if admits(req, &t.version) => {}
                        _ => return Err(format!("{t} does not satisfy the declared requirement")),
                    }
                }
                // ADR 0036: `[patch.crates-io]` redirects the declaration to
                // this git package. `found` proved the three `[patch]` tables
                // of the merged manifest, ours and theirs equal.
                (Some(src), Source::Registry) if patched_to(&found.root, &t.name, src) => {
                    match &d.req {
                        Some(req) if admits(req, &t.version) => {}
                        _ => return Err(format!("{t} does not satisfy the declared requirement")),
                    }
                    let entry = |r: Role| sh.model(r).packages.get(t);
                    if !(same_edge()
                        && entry(Role::Base).is_some()
                        && entry(Role::Base) == entry(Role::Ours)
                        && entry(Role::Base) == entry(Role::Theirs))
                    {
                        return Err(format!(
                            "the patched dependency {} is not the same in all inputs",
                            t.name
                        ));
                    }
                }
                _ => {
                    return Err(format!(
                        "{t} is not the kind of dependency the manifest declares"
                    ));
                }
            }
        }
    }
    // Features: the combination must be covered by each branch's resolution.
    for role in [Role::Ours, Role::Theirs] {
        sh.covers_combined(role, cx).map_err(|f| {
            format!(
                "the combined manifests are not proven to select what {} was resolved with: {}",
                crate::parse::role_name(role),
                f.text()
            )
        })?;
    }
    Ok(Package {
        checksum: ours.checksum.clone(),
        edges,
    })
}

/// Whether the root manifest's `[patch.crates-io]` has exactly one entry for
/// the crate `name`, and it names the git URL and reference of the locked
/// source `locked` (ADR 0036). An entry with any key besides `git`, `branch`,
/// `tag`, `rev` and `package` is not proven.
fn patched_to(root: &Manifest, name: &str, locked: &str) -> bool {
    let text = |e: &PatchEntry, k: &str| {
        e.get(k)
            .and_then(|v| v.strip_prefix("s:"))
            .map(str::to_string)
    };
    let mut entries = root
        .patch
        .get("crates-io")
        .into_iter()
        .flatten()
        .filter(|(key, e)| text(e, "package").as_ref().unwrap_or(key) == name);
    let (Some((_, entry)), None) = (entries.next(), entries.next()) else {
        return false;
    };
    let references: Vec<String> = ["branch", "tag", "rev"]
        .into_iter()
        .filter_map(|k| text(entry, k).map(|v| format!("{k}={v}")))
        .collect();
    let known = entry
        .keys()
        .all(|k| ["git", "branch", "tag", "rev", "package"].contains(&k.as_str()));
    let Some(url) = text(entry, "git") else {
        return false;
    };
    known
        && references.len() <= 1
        && names_source(
            &Source::Git {
                url,
                reference: references.into_iter().next(),
            },
            locked,
        )
}

/// `id`, if it is on a cycle in the graph of ours' and theirs' edges, with
/// `id`'s edges replaced by `edges`, leaving out the edges [`followed`] does.
fn cycle_through(sh: &Shared, found: Option<&Found>, id: &Id, edges: &BTreeSet<Id>) -> Option<Id> {
    let mut seen: BTreeSet<&Id> = BTreeSet::new();
    let mut stack: Vec<&Id> = edges.iter().filter(|to| followed(found, id, to)).collect();
    while let Some(next) = stack.pop() {
        if next == id {
            return Some(id.clone());
        }
        if !seen.insert(next) {
            continue;
        }
        for m in [&sh.models[1], &sh.models[2]] {
            if let Some(p) = m.packages.get(next) {
                stack.extend(p.edges.iter().filter(|to| followed(found, next, to)));
            }
        }
    }
    None
}

/// Whether the cycle check follows the edge `from` -> `to` (ADR 0035). It
/// skips only an edge whose name the merged manifest of the path package
/// `from` declares, and declares in dev-dependency tables alone. A registry or
/// git package, and a package whose manifest is not read, have no such
/// manifest here: all their edges are followed.
fn followed(found: Option<&Found>, from: &Id, to: &Id) -> bool {
    let Some((_, manifest)) = found.and_then(|f| f.packages.get(from)) else {
        return true;
    };
    let mut kinds = manifest
        .deps
        .iter()
        .filter(|(_, d)| d.package == to.name)
        .map(|((kind, ..), _)| *kind)
        .peekable();
    kinds.peek().is_none() || kinds.any(|k| k != Kind::Dev)
}

fn to_set(ids: &BTreeSet<&Id>) -> BTreeSet<Id> {
    ids.iter().map(|i| (*i).clone()).collect()
}

/// Removals after the per-key pass: the lower version of each crate both sides
/// bumped (M1) or added (M5), then M3: packages removed on one side and changed on the other
/// that nothing points at any more, and the dependencies they leave unused.
pub fn prune(sh: &Shared, draft: &Draft<Id, Package>, cx: &Context<'_>) -> Vec<Removal<Id>> {
    let mut out: Vec<Removal<Id>> = Vec::new();
    let mut removed: BTreeSet<Id> = BTreeSet::new();
    for g in sh.groups.borrow().iter() {
        if draft.contains_key(&g.low) {
            removed.insert(g.low.clone());
            out.push(Removal {
                key: g.low.clone(),
                proof: cx.proof(M1, vec![("kept", g.high.to_string())]),
            });
        }
    }
    for k in sh.kept.borrow().iter() {
        if draft.contains_key(&k.low) {
            removed.insert(k.low.clone());
            out.push(Removal {
                key: k.low.clone(),
                proof: cx.proof(M5, vec![("kept", k.high.to_string())]),
            });
        }
    }
    let pending = sh.pending.borrow();
    loop {
        let mut incoming: BTreeSet<&Id> = BTreeSet::new();
        let mut lost: BTreeSet<&Id> = BTreeSet::new();
        for (id, p) in draft.iter() {
            if removed.contains(id) {
                lost.extend(p.edges.iter());
            } else {
                incoming.extend(p.edges.iter());
            }
        }
        let next: Vec<Id> = draft
            .iter()
            .map(|(id, _)| id)
            .filter(|id| !removed.contains(*id) && !id.is_path() && !incoming.contains(*id))
            .filter(|id| {
                // A pending package nothing points at, or a package the removals
                // left unused that every input reached.
                pending.contains(*id)
                    || (lost.contains(*id)
                        && [Role::Base, Role::Ours, Role::Theirs].iter().all(|r| {
                            !sh.model(*r).packages.contains_key(*id)
                                || sh.reachable(*r).contains(*id)
                        }))
            })
            .cloned()
            .collect();
        if next.is_empty() {
            return out;
        }
        for id in next {
            out.push(Removal {
                key: id.clone(),
                proof: cx.proof(M3, vec![("package", id.to_string())]),
            });
            removed.insert(id);
        }
    }
}
