//! Source changes of one name and version (R12 of
//! `docs/formats/cargo-lock.md`). A change one branch made to a non-path
//! package is a one-sided move (ADR 0023); every other one is refused. This
//! module holds the conditions on the lockfiles and the proof that the merged
//! manifests declare the new source; rules F and C are applied with the other
//! moves.

use crate::codes::{self, REQUIREMENT};
use crate::manifest::Source;
use crate::model::{Id, Lock};
use crate::parse::role_name;
use crate::shared::{ROLES, Shared, admits, path_dependents};
use crate::write;
use lockmerge_core::{Context, Refusal, Role};
use semver::Version;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const CRATES_IO: [&str; 2] = [
    "registry+https://github.com/rust-lang/crates.io-index",
    "sparse+https://index.crates.io/",
];

/// `role`'s branch replaced the id `from` of base by `to`, the same name and
/// version at another source, and the other branch left `from` alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceMove {
    pub role: Role,
    pub from: Id,
    pub to: Id,
}

type Key<'a> = (&'a str, &'a Version);

/// Per (name, version), the sources each input has.
fn sources_by_version(m: &Lock) -> BTreeMap<Key<'_>, BTreeSet<&Option<String>>> {
    let mut out: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
    for id in m.packages.keys() {
        out.entry((id.name.as_str(), &id.version))
            .or_default()
            .insert(&id.source);
    }
    out
}

fn show(set: &BTreeSet<&Option<String>>) -> String {
    set.iter()
        .map(|s| s.as_deref().unwrap_or("path"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// R12: a (name, version) with one set of sources in one input and a disjoint
/// set in another is refused unless it is a one-sided move whose conditions on
/// the lockfiles hold; those moves are kept for the later rules.
pub fn check(sh: &Shared) -> Result<(), Refusal> {
    match check_all(sh).into_iter().next() {
        Some(r) => Err(r),
        None => Ok(()),
    }
}

/// Every R12 refusal, in the order [`check`] meets them. The moves are
/// recorded only when there is none.
pub fn check_all(sh: &Shared) -> Vec<Refusal> {
    let mut refusals = Vec::new();
    let per: Vec<_> = sh.models.iter().map(sources_by_version).collect();
    let mut moves: Vec<SourceMove> = Vec::new();
    for (a, b) in [(0, 1), (0, 2), (1, 2)] {
        for (key, sa) in &per[a] {
            if let Some(sb) = per[b].get(key)
                && sa.is_disjoint(sb)
            {
                match one_sided(sh, &per, *key) {
                    Ok(m) => {
                        if !moves.contains(&m) {
                            moves.push(m);
                        }
                    }
                    Err(why) => {
                        let mut facts = vec![
                            (role_name(ROLES[a]), show(sa)),
                            (role_name(ROLES[b]), show(sb)),
                        ];
                        facts.extend(why.map(|w| ("detail", w)));
                        refusals.push(Refusal::new(
                            codes::R12,
                            vec![format!("{} {}", key.0, key.1)],
                            facts,
                        ));
                    }
                }
            }
        }
    }
    if refusals.is_empty() {
        sh.source_moves.replace(moves);
    }
    refusals
}

/// The one-sided move of `key`, or why it is none. `Err(None)` when it is not
/// a change that exactly one branch made to a package of base.
fn one_sided(
    sh: &Shared,
    per: &[BTreeMap<Key<'_>, BTreeSet<&Option<String>>>],
    key: Key<'_>,
) -> Result<SourceMove, Option<String>> {
    let before = per[0].get(&key).ok_or(None)?;
    let (i, j) = match (
        per[1].get(&key) == Some(before),
        per[2].get(&key) == Some(before),
    ) {
        (false, true) => (1, 2),
        (true, false) => (2, 1),
        _ => return Err(None),
    };
    let after = per[i].get(&key).ok_or(None)?;
    let pair = "the old and the new id are not the only ones of the crate the branch changed";
    let (base, side, other) = (&sh.models[0], &sh.models[i], &sh.models[j]);

    // An unambiguous pair: the only id of the name the branch dropped and the
    // only one it added.
    let only = |a: &Lock, b: &Lock| -> Vec<Id> {
        a.packages
            .keys()
            .filter(|id| id.name == key.0 && !b.packages.contains_key(id))
            .cloned()
            .collect()
    };
    let (dropped, added) = (only(base, side), only(side, base));
    let ([from], [to]) = (dropped.as_slice(), added.as_slice()) else {
        return Err(Some(pair.into()));
    };
    if before.len() != 1 || after.len() != 1 || from.version != *key.1 || to.version != *key.1 {
        return Err(Some(pair.into()));
    }
    if from.is_path() || to.is_path() {
        return Err(Some("the change is from or to a path package".into()));
    }

    // The other branch's entry is base's, in what it resolves to and in its
    // bytes.
    let text = |m: &Lock| {
        let ids: Vec<&Id> = m.packages.keys().collect();
        write::entry(&ids, from, m.packages.get(from)?)
    };
    let same = other.packages.get(from) == base.packages.get(from)
        && text(base).is_some_and(|t| text(other) == Some(t));
    if !same {
        return Err(Some(format!(
            "the other branch changed the entry of {from}"
        )));
    }

    // No entry of the other branch gains an edge into the old or the new id.
    for (x, p) in &other.packages {
        let had = base.packages.get(x);
        if let Some(e) = [from, to]
            .into_iter()
            .find(|e| p.edges.contains(e) && !had.is_some_and(|b| b.edges.contains(e)))
        {
            return Err(Some(format!(
                "on the other branch {x} gains a dependency on {e}"
            )));
        }
    }

    // Only a manifest of a path package can show the new source.
    if !side
        .packages
        .iter()
        .any(|(id, p)| id.is_path() && p.edges.contains(to))
    {
        return Err(Some(format!(
            "no path package depends on it, so no manifest declares the source of {to}"
        )));
    }
    Ok(SourceMove {
        role: ROLES[i],
        from: from.clone(),
        to: to.clone(),
    })
}

/// Whether a declaration from `declared` names the locked source `locked`.
///
/// A git source is `git+<url>[?<key>=<value>]#<commit>`: the url and the
/// reference must be the declared ones, character for character, and the
/// commit is the one the branch locked. A value outside letters, digits, `.`,
/// `_`, `-` and `/` is not compared, since Cargo may encode it in the lockfile.
/// A registry declaration (the `registry` key is not read) names crates.io.
pub(crate) fn names_source(declared: &Source, locked: &str) -> bool {
    match declared {
        Source::Registry => CRATES_IO.contains(&locked),
        Source::Path(_) => false,
        Source::Git { url, reference } => {
            let Some((head, commit)) = locked.strip_prefix("git+").and_then(|s| s.split_once('#'))
            else {
                return false;
            };
            if commit.is_empty() || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
                return false;
            }
            if url.contains(['?', '#']) {
                return false;
            }
            match reference {
                None => head == url,
                Some(r) => {
                    let plain = r.split_once('=').is_some_and(|(_, v)| {
                        v.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b))
                    });
                    plain && head == format!("{url}?{r}")
                }
            }
        }
    }
}

/// B1 for a source change: every path package with an edge into the old or the
/// new id declares the crate, in the merged manifest, only from the new source
/// and with a requirement (if any) that the version satisfies; and one that
/// depends on the new id on the moving branch is among them.
pub fn declared(
    sh: &Shared,
    cx: &Context<'_>,
    m: &SourceMove,
    facts: &[(&'static str, String)],
) -> Result<(), Refusal> {
    let refusal = |code, detail: String| {
        let mut facts = facts.to_vec();
        facts.push(("detail", detail));
        Refusal::new(code, vec![m.to.name.clone()], facts)
    };
    let found = sh
        .found(cx)
        .map_err(|f| refusal(codes::R14, f.text().to_string()))?;
    let ids: BTreeSet<&Id> = [&m.from, &m.to].into_iter().collect();
    let mut shown = false;
    for p in path_dependents(&sh.models, &ids) {
        if found.superseded.contains(p) {
            continue;
        }
        let Some((_, manifest)) = found.packages.get(p) else {
            return Err(refusal(codes::R14, format!("no manifest for {p}")));
        };
        let decls: Vec<_> = manifest.decls_of(&m.to.name).collect();
        let source = m.to.source.as_deref().unwrap_or_default();
        if decls.is_empty() || !decls.iter().all(|d| names_source(&d.source, source)) {
            return Err(refusal(
                codes::R12,
                format!(
                    "the merged manifest of {p} does not declare the source of {}",
                    m.to
                ),
            ));
        }
        if let Some(req) = decls
            .iter()
            .filter_map(|d| d.req.as_deref())
            .find(|req| !admits(req, &m.to.version))
        {
            return Err(refusal(
                REQUIREMENT,
                format!(
                    "{p} requires {} {req}, which {} does not satisfy",
                    m.to.name, m.to.version
                ),
            ));
        }
        shown |= sh
            .model(m.role)
            .packages
            .get(p)
            .is_some_and(|x| x.edges.contains(&m.to));
    }
    if !shown {
        return Err(refusal(
            codes::R12,
            format!("no merged manifest declares the source of {}", m.to),
        ));
    }
    Ok(())
}
