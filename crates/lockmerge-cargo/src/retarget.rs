//! A change of dependency targets that no feature selection can affect (ADR
//! 0029, `docs/formats/cargo-lock.md` section 4.2).
//!
//! One branch moved the edges of a registry package P from one locked version
//! of a crate to another, and the other branch left P as in base. The lockfiles
//! and the index entries of P, of the old target and of the new one must prove
//! that no feature request of either branch can ask for more than the two
//! resolutions hold. That both targets stay in the merged set is checked on the
//! merged set, and the new edge is a request of the moving branch for ADR 0030.

use crate::index::folded;
use crate::inert::describe;
use crate::model::{Id, Package};
use crate::shared::{ROLES, Shared, names, targets};
use lockmerge_core::{Context, Role};
use std::collections::BTreeSet;

/// One accepted change of target.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Retarget {
    pub package: Id,
    pub from: Id,
    pub to: Id,
}

/// The retarget of the dependency `name` of the base package `id` by the branch
/// `role`, if every condition of ADR 0029 holds. The caller has established
/// that the other branch leaves `id` as in base.
pub(crate) fn prove(
    sh: &Shared,
    cx: &Context<'_>,
    role: Role,
    id: &Id,
    name: &str,
) -> Result<Retarget, String> {
    let (Some(before), Some(after)) = (
        sh.model(Role::Base).packages.get(id),
        sh.model(role).packages.get(id),
    ) else {
        return Err(format!("{id} is not in both lockfiles"));
    };
    // 1: a registry package of one checksum that changed targets only.
    if !id.is_registry() {
        return Err(format!("{id} is not a registry package"));
    }
    if before.checksum != after.checksum {
        return Err(format!("the checksum of {id} differs"));
    }
    if names(&before.edges) != names(&after.edges) {
        return Err(format!("{id} also gained or lost a dependency"));
    }
    let (old, new) = (targets(&before.edges, name), targets(&after.edges, name));
    let (Some(from), Some(to), 1, 1) = (old.first(), new.first(), old.len(), new.len()) else {
        return Err(format!("{id} does not have exactly one edge to {name}"));
    };
    let (from, to) = (*from, *to);

    // 2: two registry versions of one source, each the same in every input.
    if !(from.is_registry() && to.is_registry() && from.source == to.source) {
        return Err(format!(
            "{from} and {to} are not registry versions from one source"
        ));
    }
    let mut entries: Vec<&Package> = Vec::new();
    for target in [from, to] {
        let [base, ours, theirs] = ROLES.map(|r| sh.model(r).packages.get(target));
        match base {
            Some(p) if ours == base && theirs == base => entries.push(p),
            _ => {
                return Err(format!(
                    "{target} is not the same package in all three lockfiles"
                ));
            }
        }
    }

    // 3: the package always depends on the crate and no feature of it says more.
    let package = describe(cx, id, before)?;
    let on: Vec<_> = package
        .dependencies
        .iter()
        .filter(|d| d.is_on(name))
        .collect();
    if on.is_empty() {
        return Err(format!(
            "the index entry of {id} lists no dependency on {name}"
        ));
    }
    if on.iter().any(|d| d.optional) {
        return Err(format!("{id} has an optional dependency on {name}"));
    }
    let keys: BTreeSet<String> = on
        .iter()
        .map(|d| d.name.as_str())
        .chain([name])
        .map(folded)
        .collect();
    let mut items = package
        .features
        .values()
        .chain(package.features2.values())
        .flatten();
    if let Some(item) = items.find(|i| keys.contains(&folded(named(i)))) {
        return Err(format!("the [features] item {item:?} of {id} names {name}"));
    }

    // 4: the targets depend on the same crates under any feature selection.
    for (target, entry) in [from, to].into_iter().zip(entries) {
        let d = describe(cx, target, entry)?;
        if d.dependencies.iter().any(|d| d.optional) {
            return Err(format!("{target} has an optional dependency"));
        }
        let mut items = d.features.values().chain(d.features2.values()).flatten();
        if let Some(item) = items.find(|i| i.starts_with("dep:") || i.contains('/')) {
            return Err(format!("the [features] item {item:?} of {target} forwards"));
        }
    }

    Ok(Retarget {
        package: id.clone(),
        from: from.clone(),
        to: to.clone(),
    })
}

/// The dependency or feature a `[features]` item names: `x` of `x`, `dep:x`,
/// `x/f` and `x?/f`.
fn named(item: &str) -> &str {
    let item = item.strip_prefix("dep:").unwrap_or(item);
    let head = item.split('/').next().unwrap_or(item);
    head.strip_suffix('?').unwrap_or(head)
}
