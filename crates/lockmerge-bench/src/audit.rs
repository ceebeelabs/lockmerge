//! `lockmerge-bench audit`, the L3 audit (docs/02-oracle.md section 4, ADR
//! 0038): Cargo itself checks every lockfile lockmerge writes.

pub mod tree;

use crate::case::{Case, ECOSYSTEMS, case_dirs, load_case};
use crate::check::driver_dir;
use crate::classify::{CaseView, Class, Run, classify, foreign_ids, kind_of};
use crate::oracle::for_ecosystem;
use crate::replay::{DEFAULT_TIMEOUT, ReplayOpts, Replayed, replay};
use crate::util::{RunError, TempDir, run};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tree::{Files, Original};

const CARGO_TIMEOUT: Duration = Duration::from_secs(600);

/// The ecosystems Cargo can judge.
const CARGO_ECOSYSTEMS: [&str; 2] = [ECOSYSTEMS[0], ECOSYSTEMS[1]];

/// The classes of a result lockmerge wrote and `check` did not already call
/// wrong.
const AUDITED: [Class; 3] = [
    Class::ResolvedCorrect,
    Class::ResolvedUnverified,
    Class::ResolvedWaived,
];

/// How to run Cargo.
#[derive(Clone, Debug)]
pub struct CargoRun {
    pub cargo: PathBuf,
    /// `None` keeps the caller's `CARGO_HOME`.
    pub cargo_home: Option<PathBuf>,
    /// The rustup toolchain. `None` leaves the choice to the directory Cargo
    /// runs in.
    pub toolchain: Option<String>,
}

impl Default for CargoRun {
    fn default() -> Self {
        CargoRun {
            cargo: "cargo".into(),
            cargo_home: None,
            toolchain: None,
        }
    }
}

impl CargoRun {
    /// Fixes what depends on the current directory, for runs in other ones: a
    /// relative path to Cargo, and the toolchain rustup selects here (the
    /// trees have no toolchain file). A bare name is still looked up in PATH,
    /// and without rustup there is no toolchain to select.
    fn pinned(&self) -> Result<CargoRun, String> {
        let mut how = self.clone();
        if how.cargo.components().count() > 1 {
            how.cargo = std::path::absolute(&how.cargo)
                .map_err(|e| format!("{}: {e}", how.cargo.display()))?;
        }
        if how.toolchain.is_none() {
            let mut cmd = Command::new("rustup");
            cmd.args(["show", "active-toolchain"]);
            // The line is the toolchain, then ` (why it is active)`.
            how.toolchain = run(cmd, CARGO_TIMEOUT)
                .ok()
                .filter(|r| r.ok())
                .and_then(|r| {
                    let out = String::from_utf8_lossy(&r.stdout);
                    let name = out.lines().next()?.split(" (").next()?.trim();
                    (!name.is_empty()).then(|| name.to_string())
                });
        }
        Ok(how)
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new(&self.cargo);
        if let Some(home) = &self.cargo_home {
            cmd.env("CARGO_HOME", home);
        }
        if let Some(toolchain) = &self.toolchain {
            cmd.env("RUSTUP_TOOLCHAIN", toolchain);
        }
        cmd
    }
}

/// What Cargo said about one tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Accepted,
    /// Cargo's check of the lockfile failed.
    Rejected(String),
    /// Cargo failed for a reason that does not blame the lockfile.
    Failed(String),
}

/// The messages by which Cargo blames a lockfile or the resolution from it.
/// Any other failure is never counted against lockmerge.
const LOCKFILE_FAILURES: [&str; 9] = [
    "because --locked was passed",
    "needs to be updated but --locked was passed",
    "failed to parse lock file",
    "failed to select a version",
    "checksum for `",
    "specified twice in the lockfile",
    "package collision in the lockfile",
    "cyclic package dependency",
    "links to the native library",
];

impl Verdict {
    fn of_failure(stderr: String) -> Verdict {
        if LOCKFILE_FAILURES.iter().any(|m| stderr.contains(m)) {
            Verdict::Rejected(stderr)
        } else {
            Verdict::Failed(stderr)
        }
    }
}

/// `cargo metadata --locked` in the directory of the lockfile. `--locked`
/// keeps Cargo from writing it.
pub fn cargo_check(root: &Path, lockfile_path: &str, how: &CargoRun) -> Verdict {
    let dir = root.join(lockfile_path);
    let dir = dir.parent().unwrap_or(root);
    let mut cmd = how.command();
    cmd.current_dir(dir)
        .args(["metadata", "--locked", "--format-version", "1"])
        .env("CARGO_TERM_COLOR", "never");
    match run(cmd, CARGO_TIMEOUT) {
        Ok(r) if r.ok() => Verdict::Accepted,
        Ok(r) => Verdict::of_failure(r.stderr_text()),
        Err(RunError::Timeout) => Verdict::Failed("cargo: timeout".into()),
        Err(RunError::Spawn(e)) => Verdict::Failed(format!("cargo: {e}")),
    }
}

/// The class the audit gives one case.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Accepted,
    /// `resolved-wrong`: Cargo rejects what lockmerge wrote, and accepts the
    /// sides prepared the same way.
    Wrong(String),
    /// `audit-prep-failed`: unaudited.
    PrepFailed(String),
    /// Unaudited: these manifests did not merge cleanly.
    ManifestsUnmerged(Vec<String>),
}

impl Outcome {
    pub fn name(&self) -> &'static str {
        match self {
            Outcome::Accepted => "accepted",
            Outcome::Wrong(_) => "resolved-wrong",
            Outcome::PrepFailed(_) => "audit-prep-failed",
            Outcome::ManifestsUnmerged(_) => "unaudited: manifests did not merge cleanly",
        }
    }
}

pub struct Audited {
    pub id: String,
    /// The class `check` gives the case.
    pub class: Class,
    pub outcome: Outcome,
    /// The stubs written for the merged tree; empty for a restored tree.
    pub stubs: Vec<String>,
    /// The tree is a checkout of the original repository.
    pub restored: bool,
    /// Why a restore fell back to stubs.
    pub note: Option<String>,
}

pub struct AuditOpts {
    pub fixtures: PathBuf,
    /// The `lockmerge` binary the driver runs. Default: next to this binary.
    pub driver_bin: Option<PathBuf>,
    /// Per-merge limit of the replay.
    pub timeout: Duration,
    pub cargo: CargoRun,
    /// Restore mode: clone the original repositories under this directory.
    pub restore: Option<PathBuf>,
    pub jobs: usize,
}

impl AuditOpts {
    pub fn new(fixtures: PathBuf) -> Self {
        AuditOpts {
            fixtures,
            driver_bin: None,
            // Cases run side by side and no runtime is measured here.
            timeout: DEFAULT_TIMEOUT * 4,
            cargo: CargoRun::default(),
            restore: None,
            jobs: 1,
        }
    }
}

#[derive(Default)]
pub struct AuditReport {
    pub cargo_version: String,
    /// Cases replayed, audited or not.
    pub replayed: usize,
    pub cases: Vec<Audited>,
    /// Cases that could not be loaded or replayed, and missing inputs.
    pub errors: Vec<String>,
}

impl AuditReport {
    pub fn count(&self, name: &str) -> usize {
        self.cases
            .iter()
            .filter(|c| c.outcome.name() == name)
            .count()
    }

    /// No wrong merge, no error, and not a run that audited nothing although
    /// there was something to audit.
    pub fn passed(&self) -> bool {
        let checked = self.count("accepted") + self.count("resolved-wrong");
        self.errors.is_empty()
            && self.count("resolved-wrong") == 0
            && (self.cases.is_empty() || checked > 0)
    }

    pub fn render(&self) -> String {
        let mut s = String::new();
        let _ = writeln!(s, "L3 audit ({})", self.cargo_version);
        let _ = writeln!(
            s,
            "replayed {}, written by lockmerge {}",
            self.replayed,
            self.cases.len()
        );
        for name in [
            "accepted",
            "resolved-wrong",
            "audit-prep-failed",
            "unaudited: manifests did not merge cleanly",
        ] {
            let _ = writeln!(s, "  {name}: {}", self.count(name));
        }
        for c in &self.cases {
            let tree = if c.restored { "restored" } else { "stubbed" };
            let _ = writeln!(
                s,
                "\n{} [{}] {} ({tree} tree)",
                c.id,
                c.class.name(),
                c.outcome.name()
            );
            if let Some(n) = &c.note {
                let _ = writeln!(s, "  restore failed, stubbed instead: {n}");
            }
            if !c.stubs.is_empty() {
                let _ = writeln!(s, "  stubs: {}", c.stubs.join(" "));
            }
            match &c.outcome {
                Outcome::Accepted => {}
                Outcome::Wrong(why) | Outcome::PrepFailed(why) => {
                    for line in why.lines() {
                        let _ = writeln!(s, "  | {line}");
                    }
                }
                Outcome::ManifestsUnmerged(paths) => {
                    let _ = writeln!(s, "  {}", paths.join(" "));
                }
            }
        }
        for e in &self.errors {
            let _ = writeln!(s, "\nerror: {e}");
        }
        let verdict = if self.passed() { "PASS" } else { "FAIL" };
        let _ = writeln!(s, "\naudit: {verdict}");
        s
    }
}

/// The manifests of one input of the case.
fn side_manifests(case: &Case, side: &str) -> Files {
    case.manifests
        .iter()
        .filter(|m| m.side == side)
        .map(|m| (m.rel.clone(), m.bytes.clone()))
        .collect()
}

/// One input or result to put to Cargo.
struct Subject<'a> {
    lock: &'a [u8],
    manifests: &'a Files,
    /// The parent commit to check out, and the other one for a merged tree.
    commit: usize,
    merged: bool,
}

struct Preparer<'a> {
    case: &'a Case,
    original: Option<Original>,
    how: &'a CargoRun,
}

impl Preparer<'_> {
    /// Prepares a fresh tree for `subject` and runs Cargo on it.
    fn check(&self, subject: &Subject) -> (Verdict, Vec<String>) {
        let lockfile = &self.case.meta.lockfile_path;
        let prepared = (|| -> Result<(TempDir, Vec<String>), String> {
            let tmp = TempDir::new("audit").map_err(|e| e.to_string())?;
            let root = tmp.path();
            let stubs = match &self.original {
                None => tree::stub_tree(root, lockfile, subject.lock, subject.manifests)?,
                Some(original) => {
                    let parents = &self.case.meta.parents;
                    let added = subject.merged.then(|| {
                        (
                            self.case.meta.base_commit.as_str(),
                            parents[1 - subject.commit].as_str(),
                        )
                    });
                    original.checkout(root, &parents[subject.commit], added)?;
                    let known: BTreeSet<&str> =
                        self.case.manifests.iter().map(|m| m.rel.as_str()).collect();
                    tree::overlay(root, lockfile, subject.lock, subject.manifests, &known)?;
                    Vec::new()
                }
            };
            Ok((tmp, stubs))
        })();
        match prepared {
            Ok((tmp, stubs)) => (cargo_check(tmp.path(), lockfile, self.how), stubs),
            Err(e) => (Verdict::Failed(e), Vec::new()),
        }
    }

    /// Cargo's verdict on the merged tree. A rejection counts only if Cargo
    /// accepts both sides prepared the same way (ADR 0038); otherwise the
    /// preparation, not the merge, is what failed.
    fn judge(&self, locks: &[&[u8]], merged: &Files) -> (Outcome, Vec<String>) {
        let mut stubs = Vec::new();
        for lock in locks {
            let (verdict, written) = self.check(&Subject {
                lock,
                manifests: merged,
                commit: 0,
                merged: true,
            });
            stubs = written;
            let why = match verdict {
                Verdict::Accepted => continue,
                Verdict::Failed(why) => return (Outcome::PrepFailed(why), stubs),
                Verdict::Rejected(why) => why,
            };
            for (commit, side, lock) in [
                (0, "ours", &self.case.ours),
                (1, "theirs", &self.case.theirs),
            ] {
                let manifests = side_manifests(self.case, side);
                let (control, _) = self.check(&Subject {
                    lock,
                    manifests: &manifests,
                    commit,
                    merged: false,
                });
                if let Verdict::Rejected(e) | Verdict::Failed(e) = control {
                    let why = format!(
                        "cargo fails on {side} prepared the same way:\n{e}\non the merged tree:\n{why}"
                    );
                    return (Outcome::PrepFailed(why), stubs);
                }
            }
            return (Outcome::Wrong(why), stubs);
        }
        (Outcome::Accepted, stubs)
    }
}

/// Audits one replayed case. `None` if lockmerge wrote nothing to audit.
fn audit_case(
    case: &Case,
    replayed: &Replayed,
    class: Class,
    cargo: &CargoRun,
    opts: &AuditOpts,
) -> Option<Audited> {
    let (Run::Clean(lock), Run::Clean(swapped)) = (&replayed.lm, &replayed.lm_swapped) else {
        return None;
    };
    if !AUDITED.contains(&class) {
        return None;
    }
    let mut audited = Audited {
        id: case.id.clone(),
        class,
        outcome: Outcome::Accepted,
        stubs: Vec::new(),
        restored: false,
        note: None,
    };
    let merged = match &replayed.manifests {
        Some(Ok(files)) => files,
        Some(Err(paths)) => {
            audited.outcome = Outcome::ManifestsUnmerged(paths.clone());
            return Some(audited);
        }
        None => {
            audited.outcome = Outcome::PrepFailed("the merged manifests were not read".into());
            return Some(audited);
        }
    };
    let original = opts.restore.as_ref().and_then(|cache| {
        let meta = &case.meta;
        let mut commits: Vec<&str> = meta.parents.iter().map(String::as_str).collect();
        if commits.len() != 2 {
            audited.note = Some("case.toml does not record two parents".into());
            return None;
        }
        commits.push(&meta.base_commit);
        let repo = cache.join(format!("{}.git", case.id.replace('/', "-")));
        Original::fetch(repo, &meta.repository, &commits)
            .map_err(|e| audited.note = Some(e))
            .ok()
    });
    audited.restored = original.is_some();
    let preparer = Preparer {
        case,
        original,
        how: cargo,
    };
    // Both branch orders are lockfiles lockmerge writes.
    let mut locks = vec![lock.as_slice()];
    if swapped != lock {
        locks.push(swapped);
    }
    (audited.outcome, audited.stubs) = preparer.judge(&locks, merged);
    Some(audited)
}

fn cargo_version(how: &CargoRun) -> Result<String, String> {
    let mut cmd = how.command();
    cmd.arg("--version");
    match run(cmd, CARGO_TIMEOUT) {
        Ok(r) if r.ok() => Ok(String::from_utf8_lossy(&r.stdout).trim().to_string()),
        Ok(r) => Err(r.stderr_text()),
        Err(e) => Err(format!("{e:?}")),
    }
}

fn run_one(
    eco: &str,
    id: &str,
    dir: &Path,
    driver: &Path,
    cargo: &CargoRun,
    opts: &AuditOpts,
) -> Result<Option<Audited>, String> {
    let case = load_case(eco, id, dir)?;
    if !case.problems.is_empty() {
        return Err(case.problems.join("; "));
    }
    let oracle = for_ecosystem(eco).ok_or_else(|| format!("{id}: no oracle"))?;
    let foreign = foreign_ids(
        oracle.as_ref(),
        &case.base,
        &case.ours,
        &case.theirs,
        &case.expected,
    )
    .map_err(|e| format!("{id}: cannot compute the class: {e}"))?;
    let replayed = replay(
        &case,
        &ReplayOpts {
            driver_dir: Some(driver.to_path_buf()),
            timeout: opts.timeout,
        },
    )
    .map_err(|e| format!("{id}: {e}"))?;
    let view = CaseView {
        kind: kind_of(&foreign),
        expected: &case.expected,
        waiver: case.meta.waiver.as_ref(),
    };
    let verdict = classify(oracle.as_ref(), &view, &replayed.lm, &replayed.lm_swapped);
    if matches!(verdict.class, Class::Error | Class::ResolvedWrong) {
        return Err(format!(
            "{id}: {} without the audit: {}",
            verdict.class.name(),
            verdict.detail
        ));
    }
    Ok(audit_case(&case, &replayed, verdict.class, cargo, opts))
}

/// Replays every Cargo case and audits each lockfile lockmerge wrote.
pub fn audit(opts: &AuditOpts) -> Result<AuditReport, String> {
    let driver = driver_dir(opts.driver_bin.as_ref())?;
    let cargo = opts.cargo.pinned()?;
    let mut report = AuditReport {
        cargo_version: cargo_version(&cargo)?,
        ..AuditReport::default()
    };
    let mut todo = Vec::new();
    for eco in CARGO_ECOSYSTEMS {
        let dir = opts.fixtures.join(eco);
        if dir.is_dir() {
            todo.extend(case_dirs(&dir)?.into_iter().map(|(id, d)| (eco, id, d)));
        }
    }
    if todo.is_empty() {
        return Err(format!("no Cargo cases under {}", opts.fixtures.display()));
    }
    report.replayed = todo.len();

    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..opts.jobs.max(1) {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some((eco, id, dir)) = todo.get(i) else {
                        break;
                    };
                    let result = run_one(eco, id, dir, &driver, &cargo, opts);
                    if let Ok(Some(a)) = &result {
                        eprintln!("{}: {}", a.id, a.outcome.name());
                    }
                    if let Ok(mut done) = done.lock() {
                        done.push((i, result));
                    }
                }
            });
        }
    });
    let mut done = done.into_inner().map_err(|_| "an audit thread panicked")?;
    done.sort_by_key(|(i, _)| *i);
    for (_, result) in done {
        match result {
            Ok(Some(a)) => report.cases.push(a),
            Ok(None) => {}
            Err(e) => report.errors.push(e),
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verdict(stderr: &str) -> Verdict {
        Verdict::of_failure(stderr.to_string())
    }

    #[test]
    fn only_a_lockfile_message_is_a_rejection() {
        for blamed in [
            "error: cannot update the lock file /x/Cargo.lock because --locked was passed to prevent this",
            "error: failed to select a version for `a`.",
            "error: failed to parse lock file at: /x/Cargo.lock",
        ] {
            assert!(matches!(verdict(blamed), Verdict::Rejected(_)), "{blamed}");
        }
        for other in [
            "error: failed to load source for dependency `a`",
            "error: failed to download from `https://static.crates.io/a`",
            "error: failed to parse manifest at `/x/Cargo.toml`",
            "error: no matching package named `a` found",
        ] {
            assert!(matches!(verdict(other), Verdict::Failed(_)), "{other}");
        }
    }

    #[test]
    fn a_run_that_checked_nothing_does_not_pass() {
        let mut report = AuditReport::default();
        assert!(report.passed());
        report.cases.push(Audited {
            id: "c".into(),
            class: Class::ResolvedCorrect,
            outcome: Outcome::PrepFailed("x".into()),
            stubs: Vec::new(),
            restored: false,
            note: None,
        });
        assert!(!report.passed());
    }
}
