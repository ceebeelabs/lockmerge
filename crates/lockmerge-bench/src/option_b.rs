//! Measuring option B of #140: the driver accepting git's clean text merge of
//! `Cargo.lock` when lockmerge refuses. Diagnosis only: no metric, baseline or
//! gate reads it, and nothing here changes what lockmerge does.
//!
//! The structural checks are L0 and L1 of the oracle and the refusals of
//! `lockmerge check` (ADR 0004), whose numbers R5 and R6 are those of
//! docs/00-prior-art.md section 3, not the codes of the Cargo format. That
//! command does not exist yet, so this module models it:
//!
//! - `parse`: the Cargo format reads the file.
//! - `R6`: no two semver-compatible versions of one registry crate (dangling
//!   edges and duplicate ids already fail `parse` and L1).
//! - `R5`: the manifests of the merged tree agree with the lockfile. Every
//!   edge of a path package is declared, a declaration with a requirement
//!   admits the version of one of its edges, and every non-optional normal or
//!   build declaration has an edge. Dev and optional declarations without an
//!   edge are not reported, since only workspace members always have them.
//!
//! A check that cannot run never vetoes; it is listed as not run.

use crate::attribution::SavedManifests;
use crate::case::Case;
use crate::check::EcoReport;
use crate::classify::{CaseView, Class, GitOutcome, GitRun, Run, classify};
use crate::metrics::CaseResult;
use crate::oracle::{Oracle, differences};
use crate::replay::Replayed;
use crate::util::{TempDir, git_isolated, run};
use lockmerge_cargo::find::find;
use lockmerge_cargo::manifest::{Kind, Manifest};
use lockmerge_cargo::model::compat_class;
use lockmerge_cargo::parse::parse;
use lockmerge_cargo::{Id, Lock, admits};
use lockmerge_core::{Context, ManifestResult, Manifests, Role, Why};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::fs;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Check {
    L0,
    L1,
    Parse,
    R6,
    R5,
}

impl Check {
    pub fn name(self) -> &'static str {
        match self {
            Check::L0 => "L0",
            Check::L1 => "L1",
            Check::Parse => "parse",
            Check::R6 => "R6",
            Check::R5 => "R5",
        }
    }
}

/// The vetoes the projection compares.
const VETOES: [(&str, &[Check]); 3] = [
    ("no veto", &[]),
    ("veto L0, L1", &[Check::L0, Check::L1]),
    (
        "veto L0, L1, parse, R5, R6",
        &[Check::L0, Check::L1, Check::Parse, Check::R6, Check::R5],
    ),
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OptionB {
    /// How `git merge-file`, which a driver would run, differs from
    /// `git merge` on this case.
    pub merge_file: Option<String>,
    /// Git's result, when its merge is clean.
    pub clean: Option<Accepted>,
}

/// What the driver would ship under option B.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Accepted {
    /// The class the case would get with git's result as lockmerge's.
    pub class: Class,
    pub detail: String,
    /// Every check that rejects the result, with why.
    pub rejected: Vec<(Check, String)>,
    pub not_run: Vec<String>,
    /// What is wrong compared with `expected`.
    pub differences: Vec<String>,
    /// Git's result is `expected` byte for byte.
    pub identical: bool,
}

impl Accepted {
    fn vetoed_by(&self, veto: &[Check]) -> bool {
        self.rejected.iter().any(|(c, _)| veto.contains(c))
    }
}

/// The manifests of the tree a merge leaves: [`SavedManifests`], plus a file
/// that only one branch added, which the three-way merge takes as it is.
struct TreeManifests<'a>(SavedManifests<'a>);

impl Manifests for TreeManifests<'_> {
    fn merged(&self, path: &str) -> ManifestResult {
        let [base, ours, theirs] = ["base", "ours", "theirs"].map(|s| self.0.saved(s, path));
        match (base, ours, theirs) {
            (None, Some(one), None) | (None, None, Some(one)) => {
                ManifestResult::Merged(one.to_vec())
            }
            (None, Some(o), Some(t)) if o == t => ManifestResult::Merged(o.to_vec()),
            _ => self.0.merged(path),
        }
    }

    fn side(&self, role: Role, path: &str) -> Result<Vec<u8>, Why> {
        self.0.side(role, path)
    }
}

/// Each way the lockfile's path packages disagree with their manifests, or
/// why that cannot be established.
fn manifest_faults(lock: &Lock, case: &Case) -> Result<Vec<String>, String> {
    let manifests = TreeManifests(SavedManifests { case });
    let wanted: BTreeSet<Id> = lock
        .packages
        .keys()
        .filter(|id| id.is_path())
        .cloned()
        .collect();
    let found =
        find(&wanted, &case.meta.lockfile_path, &Context::new(&manifests)).map_err(|e| e.0)?;
    let mut out = Vec::new();
    for id in &wanted {
        let Some((_, manifest)) = found.packages.get(id) else {
            return Err(format!("no manifest for {id}"));
        };
        let edges = lock.packages[id].edges.iter();
        out.extend(disagreements(id, &edges.collect::<Vec<_>>(), manifest));
    }
    Ok(out)
}

fn disagreements(id: &Id, edges: &[&Id], manifest: &Manifest) -> Vec<String> {
    let mut out = Vec::new();
    for e in edges {
        if !manifest.deps.values().any(|d| d.package == e.name) {
            out.push(format!("{id} has an edge to {e} that no table declares"));
        }
    }
    for ((kind, _, _), d) in &manifest.deps {
        let mut targets = edges.iter().filter(|e| e.name == d.package).peekable();
        if targets.peek().is_none() {
            if !d.optional && *kind != Kind::Dev {
                out.push(format!("{id} has no edge for its dependency {}", d.package));
            }
        } else if let Some(req) = &d.req
            && !targets.any(|e| admits(req, &e.version))
        {
            out.push(format!(
                "{id} requires {} {req}, which no edge satisfies",
                d.package
            ));
        }
    }
    out
}

/// Two semver-compatible versions of one registry crate.
fn compatible_twins(lock: &Lock) -> Vec<String> {
    let mut seen = BTreeMap::new();
    let mut out = Vec::new();
    for id in lock.packages.keys().filter(|id| id.is_registry()) {
        let key = (&id.name, &id.source, compat_class(&id.version));
        if let Some(other) = seen.insert(key, id) {
            out.push(format!("{other} and {id} are semver-compatible"));
        }
    }
    out
}

fn check_result(
    case: &Case,
    oracle: &dyn Oracle,
    bytes: &[u8],
) -> (Vec<(Check, String)>, Vec<String>) {
    let mut rejected = Vec::new();
    let mut not_run = Vec::new();
    if let Err(e) = oracle.canonical(bytes) {
        rejected.push((Check::L0, e));
    }
    if let Err(e) = oracle.valid(bytes) {
        rejected.push((Check::L1, e));
    }
    match parse(Role::Ours, bytes) {
        Err(r) => {
            let facts: Vec<String> = r.facts.iter().map(|(k, v)| format!("{k}: {v}")).collect();
            rejected.push((
                Check::Parse,
                format!(
                    "{} {} [{}]",
                    r.code,
                    r.subjects.join(", "),
                    facts.join("; ")
                ),
            ));
            not_run.push("R5 and R6: the file does not parse".into());
        }
        Ok(lock) => {
            rejected.extend(compatible_twins(&lock).into_iter().map(|w| (Check::R6, w)));
            match manifest_faults(&lock, case) {
                Ok(faults) => rejected.extend(faults.into_iter().map(|w| (Check::R5, w))),
                Err(why) => not_run.push(format!("R5: {why}")),
            }
        }
    }
    (rejected, not_run)
}

/// `git merge-file` of the three lockfiles: the bytes when clean.
fn merge_file(case: &Case) -> Result<Option<Vec<u8>>, String> {
    let tmp = TempDir::new("merge-file").map_err(|e| e.to_string())?;
    for (name, bytes) in [
        ("base", &case.base),
        ("ours", &case.ours),
        ("theirs", &case.theirs),
    ] {
        fs::write(tmp.path().join(name), bytes).map_err(|e| e.to_string())?;
    }
    let mut cmd = git_isolated(tmp.path());
    cmd.args(["merge-file", "-p", "ours", "base", "theirs"]);
    let r = run(cmd, Duration::from_secs(30)).map_err(|e| format!("{e:?}"))?;
    match r.code {
        Some(0) => Ok(Some(r.stdout)),
        Some(c) if c > 0 && c < 128 => Ok(None),
        _ => Err(r.stderr_text()),
    }
}

/// Measures one case lockmerge refused.
pub fn measure(case: &Case, oracle: &dyn Oracle, view: &CaseView, replayed: &Replayed) -> OptionB {
    let plain = match &replayed.git {
        GitRun::Clean(b) => Some(b),
        _ => None,
    };
    let merge_file = match (merge_file(case), plain) {
        (Err(e), _) => Some(format!("merge-file failed: {e}")),
        (Ok(None), None) => None,
        (Ok(Some(a)), Some(b)) if a == *b => None,
        (Ok(Some(_)), Some(_)) => Some("both clean, with different bytes".into()),
        (Ok(Some(_)), None) => Some("merge-file is clean, git merge is not".into()),
        (Ok(None), Some(_)) => Some("git merge is clean, merge-file is not".into()),
    };
    let clean = plain.map(|bytes| {
        let as_run = |g: &GitRun| match g {
            GitRun::Conflict => Run::Refused,
            GitRun::Clean(b) => Run::Clean(b.clone()),
            GitRun::Error(e) => Run::Error(e.clone()),
        };
        let swapped = replayed
            .git_swapped
            .as_ref()
            .map_or(Run::Error("the swapped merge did not run".into()), as_run);
        let verdict = classify(oracle, view, &as_run(&replayed.git), &swapped);
        let (rejected, not_run) = check_result(case, oracle, bytes);
        let differences = differences(bytes, &case.expected)
            .unwrap_or_else(|e| vec![format!("cannot compare: {e}")]);
        Accepted {
            class: verdict.class,
            detail: verdict.detail,
            rejected,
            not_run,
            differences,
            identical: *bytes == case.expected,
        }
    });
    OptionB { merge_file, clean }
}

/// What the gate's counts would be if the driver accepted every clean git
/// result the veto does not reject.
#[derive(Debug, Default, PartialEq, Eq)]
struct Projection {
    regressions: usize,
    false_merges: usize,
    errors: usize,
    unverified: usize,
}

fn project(results: &[CaseResult], veto: &[Check], accept: bool) -> Projection {
    let mut p = Projection::default();
    for r in results {
        let shipped = r
            .option_b
            .as_ref()
            .and_then(|b| b.clean.as_ref())
            .filter(|a| accept && !a.vetoed_by(veto));
        let class = shipped.map_or(r.class, |a| a.class);
        p.regressions += usize::from(r.git == GitOutcome::CleanCorrect && class == Class::Refused);
        p.false_merges += usize::from(class == Class::ResolvedWrong);
        p.errors += usize::from(class == Class::Error);
        p.unverified += usize::from(class == Class::ResolvedUnverified);
    }
    p
}

/// The report section of one ecosystem.
pub(crate) fn section(out: &mut String, e: &EcoReport) {
    let refused: Vec<(&CaseResult, &OptionB)> = e
        .results
        .iter()
        .filter_map(|r| r.option_b.as_ref().map(|b| (r, b)))
        .collect();
    if refused.is_empty() {
        return;
    }
    let of = |g: GitOutcome| refused.iter().filter(|(r, _)| r.git == g).count();
    let _ = writeln!(
        out,
        "  Option B, accepting git's clean merge when lockmerge refuses (diagnosis only, no metric or gate uses it):"
    );
    let _ = writeln!(
        out,
        "    refused cases {}: git-clean-correct {}, git-clean-wrong {}, git-clean-unverified {}, git-conflict {}",
        refused.len(),
        of(GitOutcome::CleanCorrect),
        of(GitOutcome::CleanWrong),
        of(GitOutcome::CleanUnverified),
        of(GitOutcome::Conflict)
    );
    let differ: Vec<_> = refused
        .iter()
        .filter_map(|(r, b)| b.merge_file.as_ref().map(|w| (&r.id, w)))
        .collect();
    let _ = writeln!(
        out,
        "    cases where `git merge-file` differs from `git merge`: {}",
        differ.len()
    );
    for (id, why) in differ {
        let _ = writeln!(out, "      {id}: {why}");
    }
    for (r, b) in &refused {
        let Some(a) = &b.clean else { continue };
        // A correct result is listed only if a check would veto it.
        if a.class == Class::ResolvedCorrect && a.rejected.is_empty() {
            continue;
        }
        let checks: BTreeSet<Check> = a.rejected.iter().map(|(c, _)| *c).collect();
        let checks: Vec<&str> = checks.iter().map(|c| c.name()).collect();
        let _ = writeln!(
            out,
            "    {} {}, {} ({}): rejected by {}",
            r.id,
            r.git.name(),
            a.class.name(),
            a.detail,
            if checks.is_empty() {
                "no check".to_string()
            } else {
                checks.join(", ")
            }
        );
        for (c, why) in &a.rejected {
            let _ = writeln!(out, "      {}: {why}", c.name());
        }
        for n in &a.not_run {
            let _ = writeln!(out, "      not run: {n}");
        }
        for d in &a.differences {
            let _ = writeln!(out, "      differs: {d}");
        }
        if a.identical {
            let _ = writeln!(out, "      differs: nothing, byte for byte `expected`");
        } else if a.differences.is_empty() {
            let _ = writeln!(out, "      differs: nothing after normalization");
        }
    }
    let clean = || {
        refused
            .iter()
            .filter_map(|(r, b)| b.clean.as_ref().map(|a| (r, a)))
    };
    let vetoed = clean()
        .filter(|(r, a)| r.git == GitOutcome::CleanCorrect && !a.rejected.is_empty())
        .count();
    let _ = writeln!(
        out,
        "    git-clean-correct results a check rejects: {vetoed}"
    );
    let not_run: Vec<_> = clean()
        .flat_map(|(r, a)| a.not_run.iter().map(move |n| (&r.id, n)))
        .filter(|(_, n)| n.starts_with("R5"))
        .collect();
    let _ = writeln!(
        out,
        "    git-clean results on which R5 did not run: {}",
        not_run.len()
    );
    for (id, why) in not_run {
        let _ = writeln!(out, "      {id}: {why}");
    }
    let _ = writeln!(
        out,
        "    projected (regressions of {} git-clean-correct):",
        e.metrics.git_clean_correct
    );
    let now = [("today (refuse)", &[][..], false)];
    for (label, veto, accept) in now
        .into_iter()
        .chain(VETOES.map(|(label, veto)| (label, veto, true)))
    {
        let p = project(&e.results, veto, accept);
        let _ = writeln!(
            out,
            "      {label:<28} regressions {}, false merges {}, errors {}, unverified {}",
            p.regressions, p.false_merges, p.errors, p.unverified
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lockmerge_cargo::manifest;

    const REG: &str = "registry+https://github.com/rust-lang/crates.io-index";

    /// A lockfile where `app` depends on every listed registry package.
    fn lock(pkgs: &[(&str, &str)]) -> Lock {
        let mut s = String::from(
            "# This file is automatically @generated by Cargo.\n# It is not intended for manual editing.\nversion = 4\n\n[[package]]\nname = \"app\"\nversion = \"0.1.0\"\n",
        );
        if !pkgs.is_empty() {
            s.push_str("dependencies = [\n");
        }
        let twice = |n: &str| pkgs.iter().filter(|p| p.0 == n).count() > 1;
        for (n, v) in pkgs {
            let edge = if twice(n) {
                format!("{n} {v}")
            } else {
                n.to_string()
            };
            s.push_str(&format!(" \"{edge}\",\n"));
        }
        if !pkgs.is_empty() {
            s.push_str("]\n");
        }
        for (n, v) in pkgs {
            s.push_str(&format!(
                "\n[[package]]\nname = \"{n}\"\nversion = \"{v}\"\nsource = \"{REG}\"\nchecksum = \"aa\"\n"
            ));
        }
        parse(Role::Ours, s.as_bytes()).unwrap()
    }

    fn faults(pkgs: &[(&str, &str)], tables: &str) -> Vec<String> {
        let text = format!("[package]\nname = \"app\"\nversion = \"0.1.0\"\n{tables}");
        let manifest = manifest::parse(&text, "", None).unwrap();
        let lock = lock(pkgs);
        let (id, app) = lock.packages.iter().find(|(id, _)| id.is_path()).unwrap();
        disagreements(id, &app.edges.iter().collect::<Vec<_>>(), &manifest)
    }

    #[test]
    fn a_lockfile_that_agrees_with_its_manifest_has_no_fault() {
        let tables = "[dependencies]\ndep = \"1\"\n";
        assert_eq!(faults(&[("dep", "1.2.0")], tables), Vec::<String>::new());
    }

    #[test]
    fn stale_missing_and_unsatisfied_edges_are_faults() {
        let stale = faults(&[("dep", "1.0.0")], "");
        assert!(stale[0].contains("no table declares"), "{stale:?}");
        let missing = faults(&[], "[dependencies]\ndep = \"1\"\n");
        assert!(missing[0].contains("has no edge"), "{missing:?}");
        let old = faults(&[("dep", "1.0.0")], "[dependencies]\ndep = \"2\"\n");
        assert!(old[0].contains("no edge satisfies"), "{old:?}");
    }

    #[test]
    fn optional_and_dev_declarations_may_lack_an_edge() {
        let tables = "[dependencies]\na = { version = \"1\", optional = true }\n[dev-dependencies]\nb = \"1\"\n";
        assert!(faults(&[], tables).is_empty());
        // The same declaration as a build dependency must have one.
        assert_eq!(faults(&[], "[build-dependencies]\nb = \"1\"\n").len(), 1);
    }

    #[test]
    fn two_compatible_versions_are_twins_and_incompatible_ones_are_not() {
        assert_eq!(
            compatible_twins(&lock(&[("d", "1.0.0"), ("d", "1.1.0")])).len(),
            1
        );
        assert!(compatible_twins(&lock(&[("d", "1.0.0"), ("d", "2.0.0")])).is_empty());
    }
}
