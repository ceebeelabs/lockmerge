//! Per-rule and per-code attribution (docs/03-architecture.md section 3).
//!
//! The classification of a case comes from real `git merge` and the oracle.
//! To say *which rule* applied or *which code* refused, the bench also runs
//! the registered [`Format`] in process on the same bytes and reads its
//! [`Report`]. The two must agree on the outcome; if they do not, the case is
//! an `error`. That also catches a driver that misidentified the commits.

use crate::case::Case;
use crate::classify::Run;
use crate::util::{TempDir, git_isolated, run};
use lockmerge_core::{
    Context, Format, Inputs, ManifestResult, Manifests, Outcome, Refusal, Report, Role, Why,
};
use std::fs;
use std::path::Path;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attribution {
    pub format: String,
    /// Every applied rule id, one entry per accepted unit.
    pub applied: Vec<String>,
    /// The primary refusal's code, when the format refused.
    pub refusal: Option<String>,
    /// The primary refusal's subjects and facts as text, so a report can say
    /// why, not only which code.
    pub refusal_detail: Option<String>,
    /// Codes of non-fatal refusals that did not end the merge.
    pub downgrades: Vec<String>,
    /// The merged bytes, when the format merged.
    pub merged: Option<Vec<u8>>,
    /// Every refusal the case would get, when the format refused. Read only
    /// by the report: no metric, baseline or gate uses it.
    pub diagnosis: Option<Diagnosed>,
}

/// The format's diagnosis of a refused case as text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Diagnosed {
    /// Each refusal's code and its subjects and facts, in the order found.
    pub refusals: Vec<(String, String)>,
    /// The checks that could not run (see `lockmerge_core::Diagnosis`).
    pub not_run: Vec<String>,
}

/// The merged manifest of a path, from the case's saved manifests: the three
/// sides run through `git merge-file`, as the driver's `Git` implementation
/// does. Anything it cannot establish is `Unavailable`, the safe direction.
pub(crate) struct SavedManifests<'a> {
    pub(crate) case: &'a Case,
}

impl SavedManifests<'_> {
    pub(crate) fn saved(&self, side: &str, path: &str) -> Option<&[u8]> {
        self.case
            .manifests
            .iter()
            .find(|m| m.side == side && m.rel == path)
            .map(|m| m.bytes.as_slice())
    }
}

impl Manifests for SavedManifests<'_> {
    fn side(&self, role: Role, repo_path: &str) -> Result<Vec<u8>, Why> {
        let name = match role {
            Role::Base => "base",
            Role::Ours => "ours",
            Role::Theirs => "theirs",
        };
        self.saved(name, repo_path)
            .map(<[u8]>::to_vec)
            .ok_or_else(|| Why(format!("`{repo_path}` is not saved on {name}")))
    }

    /// ADR 0037, over the saved manifests, which are all a replay commits.
    fn added(&self, repo_path: &str) -> Option<Role> {
        let has = |side: &str| self.saved(side, repo_path).is_some();
        let role = match (has("base"), has("ours"), has("theirs")) {
            (false, true, false) => Role::Ours,
            (false, false, true) => Role::Theirs,
            _ => return None,
        };
        let deleted = self.case.manifests.iter().any(|m| {
            m.side == "base"
                && ["ours", "theirs"]
                    .iter()
                    .any(|s| self.saved(s, &m.rel).is_none())
        });
        (!deleted).then_some(role)
    }

    fn merged(&self, repo_path: &str) -> ManifestResult {
        if let Some(role) = self.added(repo_path) {
            return match self.side(role, repo_path) {
                Ok(bytes) => ManifestResult::Merged(bytes),
                Err(why) => ManifestResult::Unavailable(why),
            };
        }
        let (Some(b), Some(o), Some(t)) = (
            self.saved("base", repo_path),
            self.saved("ours", repo_path),
            self.saved("theirs", repo_path),
        ) else {
            return ManifestResult::Unavailable(Why(format!(
                "`{repo_path}` is not saved on all three sides"
            )));
        };
        if o == t || b == t {
            return ManifestResult::Merged(o.to_vec());
        }
        if b == o {
            return ManifestResult::Merged(t.to_vec());
        }
        let unavailable = |m: String| ManifestResult::Unavailable(Why(m));
        let tmp = match TempDir::new("manifest") {
            Ok(t) => t,
            Err(e) => return unavailable(e.to_string()),
        };
        for (name, bytes) in [("ours", o), ("base", b), ("theirs", t)] {
            if let Err(e) = fs::write(tmp.path().join(name), bytes) {
                return unavailable(e.to_string());
            }
        }
        let mut cmd = git_isolated(tmp.path());
        cmd.args(["merge-file", "-p", "ours", "base", "theirs"]);
        match run(cmd, Duration::from_secs(30)) {
            Ok(r) if r.code == Some(0) => ManifestResult::Merged(r.stdout),
            Ok(r) if matches!(r.code, Some(c) if c > 0 && c < 128) => {
                // The same text with the base shown, for the format to read
                // (ADR 0019).
                let mut cmd = git_isolated(tmp.path());
                cmd.args([
                    "merge-file",
                    "-p",
                    "--diff3",
                    "-L",
                    "ours",
                    "-L",
                    "base",
                    "-L",
                    "theirs",
                    "ours",
                    "base",
                    "theirs",
                ]);
                match run(cmd, Duration::from_secs(30)) {
                    Ok(d) if matches!(d.code, Some(c) if c > 0 && c < 128) => {
                        ManifestResult::Conflicted(d.stdout)
                    }
                    _ => ManifestResult::Conflict,
                }
            }
            Ok(r) => unavailable(format!("git merge-file: {}", r.stderr_text())),
            Err(_) => unavailable("git merge-file did not finish".into()),
        }
    }
}

fn detail_of(r: &Refusal) -> String {
    let facts: Vec<String> = r.facts.iter().map(|(k, v)| format!("{k}: {v}")).collect();
    format!("{} [{}]", r.subjects.join(", "), facts.join("; "))
}

fn from_report(report: &Report) -> Attribution {
    let (refusal, refusal_detail, merged) = match &report.outcome {
        Outcome::Refused(r) => (Some(r.code.to_string()), Some(detail_of(r)), None),
        Outcome::Clean(c) => (None, None, Some(c.bytes().to_vec())),
    };
    Attribution {
        format: report.format.to_string(),
        applied: report.applied.iter().map(|a| a.rule.to_string()).collect(),
        refusal,
        refusal_detail,
        downgrades: report
            .downgrades
            .iter()
            .map(|r| r.code.to_string())
            .collect(),
        merged,
        diagnosis: None,
    }
}

/// Runs the format that claims the case's lockfile name. `Ok(None)` when no
/// registered format does (the tables then have nothing to count).
pub fn attribute(formats: &[&dyn Format], case: &Case) -> Result<Option<Attribution>, String> {
    let name = Path::new(&case.meta.lockfile_path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let Some(format) = formats.iter().find(|f| f.matches(name)) else {
        return Ok(None);
    };
    let manifests = SavedManifests { case };
    // The same cache the replay gives the driver: the case's own, never the
    // machine's, so the in-process merge and the driver's agree.
    let home = crate::replay::case_cargo_home(case)?;
    let index = lockmerge_env::CargoHome::new(home.path());
    let cx = Context::new(&manifests).with_index(&index);
    let inputs = Inputs {
        base: &case.base,
        ours: &case.ours,
        theirs: &case.theirs,
        path: &case.meta.lockfile_path,
    };
    match format.merge(&inputs, &cx) {
        Ok(report) => {
            let mut attribution = from_report(&report);
            // The diagnosis only for a refusal, and only to read: the merge
            // above stays the verdict.
            if attribution.refusal.is_some() {
                let d = format
                    .diagnose(&inputs, &cx)
                    .map_err(|e| format!("format {} failed to diagnose: {e}", format.id()))?;
                attribution.diagnosis = Some(Diagnosed {
                    refusals: d
                        .refusals
                        .iter()
                        .map(|r| (r.code.to_string(), detail_of(r)))
                        .collect(),
                    not_run: d.not_run,
                });
            }
            Ok(Some(attribution))
        }
        Err(e) => Err(format!("format {} failed: {e}", format.id())),
    }
}

/// `Some(reason)` when the in-process run and the git run disagree.
pub fn disagreement(attr: &Attribution, run: &Run) -> Option<String> {
    match (run, &attr.merged, &attr.refusal) {
        (Run::Error(_), _, _) => None,
        (Run::Refused, None, Some(_)) => None,
        (Run::Clean(b), Some(m), _) if b == m => None,
        (Run::Clean(_), Some(_), _) => {
            Some("the driver's result differs from the in-process merge".to_string())
        }
        (Run::Clean(_), None, _) => {
            Some("git merged cleanly but the format refused in process".to_string())
        }
        (Run::Refused, Some(_), _) => {
            Some("git left the file unmerged but the format merged in process".to_string())
        }
        (Run::Refused, None, None) => Some("the in-process run has no outcome".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attr(merged: Option<&[u8]>, refusal: Option<&str>) -> Attribution {
        Attribution {
            format: "toy".into(),
            applied: vec![],
            refusal: refusal.map(str::to_string),
            refusal_detail: None,
            downgrades: vec![],
            merged: merged.map(<[u8]>::to_vec),
            diagnosis: None,
        }
    }

    #[test]
    fn a_refusal_keeps_its_subjects_and_facts() {
        use lockmerge_core::{FormatId, ReasonCode, Refusal};
        let refusal = Refusal::new(
            ReasonCode::new(FormatId("toy"), "R14"),
            vec!["serde".to_string()],
            vec![("detail", "the table `patch` is not read".to_string())],
        );
        let report = Report {
            format: FormatId("toy"),
            outcome: Outcome::Refused(refusal),
            applied: vec![],
            downgrades: vec![],
            also_refused: vec![],
        };
        let a = from_report(&report);
        assert_eq!(a.refusal.as_deref(), Some("toy.R14"));
        assert_eq!(
            a.refusal_detail.as_deref(),
            Some("serde [detail: the table `patch` is not read]")
        );
    }

    #[test]
    fn agreement_and_each_kind_of_disagreement() {
        assert!(disagreement(&attr(None, Some("toy.R1")), &Run::Refused).is_none());
        assert!(disagreement(&attr(Some(b"x"), None), &Run::Clean(b"x".to_vec())).is_none());
        assert!(disagreement(&attr(Some(b"x"), None), &Run::Clean(b"y".to_vec())).is_some());
        assert!(disagreement(&attr(None, Some("toy.R1")), &Run::Clean(b"y".to_vec())).is_some());
        assert!(disagreement(&attr(Some(b"x"), None), &Run::Refused).is_some());
    }
}

#[cfg(test)]
mod added_tests {
    use super::*;
    use crate::case::{ManifestFile, Meta};
    use crate::classify::Kind;

    fn case(manifests: &[(&str, &str)]) -> Case {
        Case {
            id: String::new(),
            ecosystem: String::new(),
            meta: Meta {
                repository: String::new(),
                license: String::new(),
                merge_commit: String::new(),
                base_commit: String::new(),
                parents: Vec::new(),
                lockfile_path: "Cargo.lock".into(),
                kind: Kind::Reachable,
                foreign_count: None,
                waiver: None,
                pr_branch: false,
            },
            base: Vec::new(),
            ours: Vec::new(),
            theirs: Vec::new(),
            expected: Vec::new(),
            manifests: manifests
                .iter()
                .map(|(side, rel)| ManifestFile {
                    side: side.to_string(),
                    rel: rel.to_string(),
                    bytes: rel.as_bytes().to_vec(),
                })
                .collect(),
            index: Vec::new(),
            problems: Vec::new(),
        }
    }

    /// ADR 0037 over saved manifests, as the driver does over git trees.
    #[test]
    fn a_saved_manifest_of_one_branch_is_added_unless_one_is_deleted() {
        const NEW: &str = "new/Cargo.toml";
        let kept = [
            ("base", "Cargo.toml"),
            ("ours", "Cargo.toml"),
            ("theirs", "Cargo.toml"),
            ("theirs", NEW),
        ];
        let one = case(&kept);
        let manifests = SavedManifests { case: &one };
        assert_eq!(manifests.added(NEW), Some(Role::Theirs));
        assert_eq!(
            manifests.merged(NEW),
            ManifestResult::Merged(NEW.as_bytes().to_vec())
        );

        let mut both = kept.to_vec();
        both.push(("ours", NEW));
        assert_eq!(SavedManifests { case: &case(&both) }.added(NEW), None);
        let mut deleted = kept.to_vec();
        deleted.push(("base", "old/Cargo.toml"));
        deleted.push(("theirs", "old/Cargo.toml"));
        let deleted = case(&deleted);
        let manifests = SavedManifests { case: &deleted };
        assert_eq!(manifests.added(NEW), None);
        assert!(matches!(
            manifests.merged(NEW),
            ManifestResult::Unavailable(_)
        ));
    }
}
