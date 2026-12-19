//! Printing the metrics (docs/02-oracle.md section 5). The rate and its lower
//! bound are always printed side by side.

use crate::attribution::Diagnosed;
use crate::check::{CheckOutcome, EcoReport};
use crate::classify::{Class, GitOutcome};
use crate::metrics::CaseResult;
use crate::option_b;
use lockmerge_core::Format;
use lockmerge_core::engine::{CORE_CODES, CORE_RULES, WHOLE_SET};
use std::collections::BTreeMap;
use std::fmt::Write;

fn pct(x: Option<f64>) -> String {
    x.map_or("n/a".to_string(), |v| format!("{:.1}%", v * 100.0))
}

/// The formats an ecosystem directory uses: `cargo` and `cargo-agent` both
/// use the format `cargo`.
fn format_of(ecosystem: &str) -> &str {
    ecosystem.strip_suffix("-agent").unwrap_or(ecosystem)
}

/// Rows of `counts`, zero-filled with `registry` and with any key that the
/// registry does not know listed last.
fn zero_filled(
    registry: Vec<String>,
    counts: &BTreeMap<String, usize>,
) -> Vec<(String, usize, bool)> {
    let mut rows: Vec<(String, usize, bool)> = registry
        .iter()
        .map(|k| (k.clone(), counts.get(k).copied().unwrap_or(0), true))
        .collect();
    for (k, n) in counts {
        if !registry.contains(k) {
            rows.push((k.clone(), *n, false));
        }
    }
    rows
}

fn table(out: &mut String, title: &str, rows: &[(String, usize, bool)]) {
    let _ = writeln!(out, "  {title}:");
    if rows.is_empty() {
        let _ = writeln!(out, "    (no registered entries)");
    }
    for (k, n, known) in rows {
        let note = if *known {
            ""
        } else {
            "  (not in the registry)"
        };
        let _ = writeln!(out, "    {k:<28} {n}{note}");
    }
}

fn eco_section(out: &mut String, e: &EcoReport, formats: &[&dyn Format]) {
    let m = &e.metrics;
    let _ = writeln!(out, "== {} ==", e.name);
    let _ = writeln!(
        out,
        "  cases {} (reachable {}, re-resolved {}); fixtures {} bytes deduplicated (checked against the budget), {} bytes on disk",
        m.n, m.reachable, m.re_resolved, e.size.unique, e.size.raw
    );
    let _ = writeln!(
        out,
        "  Reachable resolution rate (headline): {}/{} = {}, 95% Wilson lower bound {:.1}%",
        m.s_r,
        m.c_r,
        pct(m.reachable_rate()),
        m.reachable_lower_bound() * 100.0
    );
    if m.pb_n > 0 {
        // Their own group, so the rate can be read apart from the headline
        // (ADR 0021); they are also counted in the headline above.
        let _ = writeln!(
            out,
            "  PR-branch merges (ADR 0021): {} cases, reachable {}; reachable resolution rate {}/{}",
            m.pb_n, m.pb_reachable, m.pb_s_r, m.pb_c_r
        );
    }
    let _ = writeln!(
        out,
        "  Rate over all git conflicts: {}/{} = {}",
        m.s_r,
        m.c_r + m.c_x,
        pct(m.all_conflicts_rate())
    );
    let _ = writeln!(
        out,
        "  Re-resolved: refused-correct {}, resolved-unverified {}, resolved-wrong {}",
        m.re_refused_correct, m.re_unverified, m.re_wrong
    );
    let _ = writeln!(
        out,
        "  Coverage: {}/{} reachable resolved correctly; git-clean-wrong {}",
        m.resolved_correct_reachable, m.reachable, m.git_clean_wrong
    );
    let _ = writeln!(
        out,
        "  False merges {} (must be 0); errors {} (must be 0); regressions {} of {} git-clean-correct (target 0; v1 allows 5%); exact {}",
        m.false_merges, m.errors, m.regressions, m.git_clean_correct, m.exact
    );
    let _ = writeln!(
        out,
        "  Runtime per case: median {} ms, p95 {} ms, max {} ms",
        m.millis_median, m.millis_p95, m.millis_max
    );
    if let Some(b) = &e.baseline {
        let _ = writeln!(
            out,
            "  Baseline: rate >= {}/{}, cases >= {}, reachable >= {}, unverified <= {}, regressions <= {}",
            b.min_rate_resolved,
            b.min_rate_of,
            b.min_cases,
            b.min_reachable,
            b.max_unverified,
            b.max_regressions
        );
    }
    let _ = writeln!(out, "  lockmerge classes:");
    for c in Class::ALL {
        let _ = writeln!(
            out,
            "    {:<22} {}",
            c.name(),
            m.classes.get(c.name()).copied().unwrap_or(0)
        );
    }
    let _ = writeln!(out, "  plain git outcomes:");
    for g in [
        GitOutcome::Conflict,
        GitOutcome::CleanCorrect,
        GitOutcome::CleanWrong,
        GitOutcome::CleanUnverified,
        GitOutcome::Error,
    ] {
        let _ = writeln!(
            out,
            "    {:<22} {}",
            g.name(),
            m.git_outcomes.get(g.name()).copied().unwrap_or(0)
        );
    }
    if !m.waived.is_empty() {
        let _ = writeln!(
            out,
            "  Waived (reviewed, not counted as correct): {}",
            m.waived.join(", ")
        );
    }

    let fmt_id = format_of(&e.name);
    let mut rules: Vec<String> = CORE_RULES.iter().map(|r| r.id.to_string()).collect();
    let mut codes: Vec<String> = CORE_CODES.iter().map(|c| c.code.to_string()).collect();
    for f in formats.iter().filter(|f| f.id().0 == fmt_id) {
        rules.extend(f.rules().iter().map(|r| r.id.to_string()));
        codes.extend(f.codes().iter().map(|c| c.code.to_string()));
    }
    let has_format = formats.iter().any(|f| f.id().0 == fmt_id);
    if !has_format {
        let _ = writeln!(
            out,
            "  (no `{fmt_id}` format is registered in this build: rule and code counts cover the core registry only)"
        );
    }
    table(
        out,
        "Rules applied (zero-filled from the registries)",
        &zero_filled(rules, &m.applied),
    );
    table(
        out,
        "Refusals by code (zero-filled)",
        &zero_filled(codes.clone(), &m.refusals),
    );
    table(
        out,
        "Downgrades by code (zero-filled)",
        &zero_filled(codes, &m.downgrades),
    );

    // Why each case was refused for an unavailable input (R14) or because
    // both branches changed one package's dependencies (R6), so the causes
    // can be counted and the common ones fixed.
    for (suffix, title) in [
        (".R14", "an unavailable input (R14)"),
        (
            ".R6",
            "both branches changing one package's dependencies (R6)",
        ),
    ] {
        let listed: Vec<_> = e
            .results
            .iter()
            .filter_map(|r| {
                let a = r.attribution.as_ref()?;
                let code = a.refusal.as_deref()?;
                code.ends_with(suffix)
                    .then_some((r, a.refusal_detail.as_deref()))
            })
            .collect();
        if listed.is_empty() {
            continue;
        }
        let _ = writeln!(out, "  Refusals for {title}, with the cause:");
        for (r, detail) in listed {
            let _ = writeln!(out, "    {}: {}", r.id, detail.unwrap_or("(no detail)"));
        }
    }

    diagnosis_section(out, e);
    option_b::section(out, e);

    let notable: Vec<_> = e
        .results
        .iter()
        .filter(|r| matches!(r.class, Class::ResolvedWrong | Class::Error))
        .collect();
    if !notable.is_empty() {
        let _ = writeln!(out, "  Failing cases:");
        for r in notable {
            let _ = writeln!(out, "    {} {}: {}", r.id, r.class.name(), r.detail);
        }
    }
}

/// A code without its format prefix: `cargo.R14` is `R14`.
fn short(code: &str) -> &str {
    code.split_once('.').map_or(code, |(_, c)| c)
}

/// One group of refused cases for the diagnosis: those that refused with
/// every code in their set.
struct Blocked<'a> {
    id: &'a str,
    /// The distinct codes, sorted.
    set: Vec<&'a str>,
    diagnosed: &'a Diagnosed,
}

fn blocked<'a>(results: &'a [CaseResult], regression: bool) -> Vec<Blocked<'a>> {
    results
        .iter()
        .filter(|r| {
            r.class == Class::Refused
                && r.git
                    == if regression {
                        GitOutcome::CleanCorrect
                    } else {
                        GitOutcome::Conflict
                    }
        })
        .filter_map(|r| {
            let d = r.attribution.as_ref()?.diagnosis.as_ref()?;
            let mut set: Vec<&str> = d.refusals.iter().map(|(c, _)| short(c)).collect();
            set.sort_unstable();
            set.dedup();
            (!set.is_empty()).then_some(Blocked {
                id: &r.id,
                set,
                diagnosed: d,
            })
        })
        .collect()
}

/// The diagnosis of every refused case: all of its refusals, how many cases
/// each exact set of codes blocks, how many each code blocks alone (those
/// resolve if only that rule is relaxed) and how many have checks not run.
/// Nothing here feeds a metric, a baseline or the gate.
fn diagnosis_section(out: &mut String, e: &EcoReport) {
    for (regression, label) in [
        (false, "reachable refused conflicts"),
        (true, "git-clean regressions"),
    ] {
        let cases = blocked(&e.results, regression);
        if cases.is_empty() {
            continue;
        }
        let _ = writeln!(
            out,
            "  Diagnosis of {label} ({} cases; every refusal each would get, not only the first; diagnosis only, no metric or gate uses it):",
            cases.len()
        );
        for c in &cases {
            let _ = writeln!(out, "    {} [{label}]:", c.id);
            for (code, detail) in &c.diagnosed.refusals {
                let _ = writeln!(out, "      {}: {detail}", short(code));
            }
            for n in c.diagnosed.not_run.iter().filter(|n| *n != WHOLE_SET) {
                let _ = writeln!(out, "      not run: {n}");
            }
        }
        let mut sets: BTreeMap<String, usize> = BTreeMap::new();
        // Per code: cases whose observed set is only that code, split into
        // complete diagnoses and incomplete ones (checks not run).
        let mut alone: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
        for c in &cases {
            *sets.entry(format!("{{{}}}", c.set.join(", "))).or_default() += 1;
            for code in &c.set {
                alone.entry(code).or_default();
            }
            if let [code] = c.set.as_slice() {
                let e = alone.entry(code).or_default();
                if c.diagnosed.not_run.iter().any(|n| n != WHOLE_SET) {
                    e.1 += 1;
                } else {
                    e.0 += 1;
                }
            }
        }
        let mut sets: Vec<_> = sets.into_iter().collect();
        sets.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let _ = writeln!(out, "    {label} by the exact set of observed codes:");
        for (set, n) in sets {
            let _ = writeln!(out, "      {set:<28} {n}");
        }
        let _ = writeln!(
            out,
            "    {label} with one observed code, per code (potential sole blockers: relaxing the rule may not resolve the case; the whole-set checks run only when nothing else refuses; \"incomplete\" means other checks were not run and may hide more blockers):"
        );
        for (code, (complete, incomplete)) in alone {
            let _ = writeln!(
                out,
                "      {code:<28} {complete} complete, {incomplete} incomplete"
            );
        }
        let not_run = cases
            .iter()
            .filter(|c| c.diagnosed.not_run.iter().any(|n| n != WHOLE_SET))
            .count();
        let _ = writeln!(
            out,
            "    {label} with checks not run (their lists may be incomplete): {not_run} (the whole-set checks run only when nothing else refuses, so they are not counted)"
        );
    }
}

pub fn render(outcome: &CheckOutcome, formats: &[&dyn Format]) -> String {
    let mut out = String::new();
    for e in &outcome.ecosystems {
        eco_section(&mut out, e, formats);
    }
    let _ = writeln!(
        out,
        "oracle self-test: {}",
        match &outcome.selftest {
            Ok(()) => "passed".to_string(),
            Err(e) => format!("FAILED: {e}"),
        }
    );
    if outcome.passed() {
        let _ = writeln!(out, "bench gate: PASSED");
    } else {
        let _ = writeln!(out, "bench gate: FAILED");
        for f in &outcome.failures {
            let _ = writeln!(out, "  - {f}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_zero_filled_and_strangers_flagged() {
        let mut counts = BTreeMap::new();
        counts.insert("a.X".to_string(), 2);
        counts.insert("z.Y".to_string(), 1);
        let rows = zero_filled(vec!["a.X".into(), "a.W".into()], &counts);
        assert_eq!(
            rows,
            vec![
                ("a.X".to_string(), 2, true),
                ("a.W".to_string(), 0, true),
                ("z.Y".to_string(), 1, false)
            ]
        );
    }

    #[test]
    fn r14_refusals_are_listed_with_their_cause_and_others_are_not() {
        use crate::attribution::Attribution;
        use crate::classify::Kind;
        use crate::metrics::compute;
        let result = |id: &str, code: &str, detail: &str| crate::metrics::CaseResult {
            id: id.into(),
            kind: Kind::Reachable,
            git: GitOutcome::Conflict,
            class: Class::Refused,
            detail: String::new(),
            millis: 1,
            exact: false,
            attribution: Some(Attribution {
                format: "toy".into(),
                applied: vec![],
                refusal: Some(code.into()),
                refusal_detail: Some(detail.into()),
                downgrades: vec![],
                merged: None,
                diagnosis: None,
            }),
            waived: false,
            pr_branch: false,
            option_b: None,
        };
        let results = vec![
            result("a", "toy.R14", "x [detail: no manifest]"),
            result("b", "toy.R15", "y [detail: two ids]"),
            result("c", "toy.R6", "z [detail: the manifest differs]"),
        ];
        let e = EcoReport {
            name: "toy".into(),
            metrics: compute(&results),
            baseline: None,
            results,
            size: crate::case::TreeSize::default(),
        };
        let mut out = String::new();
        eco_section(&mut out, &e, &[]);
        assert!(out.contains("    a: x [detail: no manifest]"), "{out}");
        assert!(!out.contains("two ids"), "{out}");
        assert!(out.contains("(R6), with the cause:"), "{out}");
        assert!(
            out.contains("    c: z [detail: the manifest differs]"),
            "{out}"
        );
    }

    fn diagnosed(
        id: &str,
        git: GitOutcome,
        refusals: &[(&str, &str)],
        not_run: &[&str],
    ) -> crate::metrics::CaseResult {
        use crate::attribution::Attribution;
        crate::metrics::CaseResult {
            id: id.into(),
            kind: crate::classify::Kind::Reachable,
            git,
            class: Class::Refused,
            detail: String::new(),
            millis: 1,
            exact: false,
            attribution: Some(Attribution {
                format: "toy".into(),
                applied: vec![],
                refusal: Some(refusals[0].0.into()),
                refusal_detail: None,
                downgrades: vec![],
                merged: None,
                diagnosis: Some(Diagnosed {
                    refusals: refusals
                        .iter()
                        .map(|(c, d)| (c.to_string(), d.to_string()))
                        .collect(),
                    not_run: not_run.iter().map(|n| n.to_string()).collect(),
                }),
            }),
            waived: false,
            pr_branch: false,
            option_b: None,
        }
    }

    fn section(results: Vec<crate::metrics::CaseResult>) -> String {
        let e = EcoReport {
            name: "toy".into(),
            metrics: crate::metrics::compute(&results),
            baseline: None,
            results,
            size: crate::case::TreeSize::default(),
        };
        let mut out = String::new();
        diagnosis_section(&mut out, &e);
        out
    }

    #[test]
    fn the_diagnosis_lists_every_refusal_and_counts_sets_and_sole_blockers() {
        let c = GitOutcome::Conflict;
        let out = section(vec![
            diagnosed("a", c, &[("toy.R14", "x [d: one]")], &[]),
            diagnosed("b", c, &[("toy.R14", "y [d: two]")], &["decisions"]),
            diagnosed(
                "c",
                c,
                &[("toy.R14", "z"), ("toy.FEATURES", "w"), ("toy.R14", "v")],
                &[engine_whole_set()],
            ),
            diagnosed("d", c, &[("toy.FEATURES", "u")], &[]),
            diagnosed("e", GitOutcome::CleanCorrect, &[("toy.R15", "t")], &[]),
        ]);
        // Every refusal of a case, in the order found, duplicates kept.
        assert!(
            out.contains(
                "      R14: z
      FEATURES: w
      R14: v
"
            ),
            "{out}"
        );
        // The exact sets.
        assert!(out.contains("{R14}                        2"), "{out}");
        assert!(out.contains("{FEATURES, R14}              1"), "{out}");
        assert!(out.contains("{FEATURES}                   1"), "{out}");
        // Alone: R14 blocks a and b alone, FEATURES only d.
        assert!(
            out.contains(
                "      R14                          1 complete, 1 incomplete
"
            ),
            "{out}"
        );
        assert!(
            out.contains(
                "      FEATURES                     1 complete, 0 incomplete
"
            ),
            "{out}"
        );
        // One case has a check not run; the whole-set entry is not counted.
        assert!(out.contains("(their lists may be incomplete): 1 "), "{out}");
        assert!(
            out.contains(
                "      not run: decisions
"
            ),
            "{out}"
        );
        // The regression is its own labeled group, not mixed into the first.
        assert!(
            out.contains("Diagnosis of git-clean regressions (1 cases"),
            "{out}"
        );
        assert!(
            out.contains("Diagnosis of reachable refused conflicts (4 cases"),
            "{out}"
        );
        assert!(
            out.contains(
                "    e [git-clean regressions]:
      R15: t
"
            ),
            "{out}"
        );
    }

    #[test]
    fn a_sole_observed_code_with_checks_not_run_is_flagged_incomplete() {
        // Only R1 was observed, and the later checks did not run: relaxing
        // R1 is not claimed to resolve the case.
        let out = section(vec![diagnosed(
            "a",
            GitOutcome::Conflict,
            &[("toy.R1", "v")],
            &["the conflict decisions"],
        )]);
        assert!(
            out.contains("      R1                           0 complete, 1 incomplete\n"),
            "{out}"
        );
        assert!(out.contains("potential sole blockers"), "{out}");
        assert!(!out.contains("resolved if only"), "{out}");
    }

    #[test]
    fn a_git_clean_wrong_refusal_is_not_a_reachable_refused_conflict() {
        let out = section(vec![diagnosed(
            "a",
            GitOutcome::CleanWrong,
            &[("toy.R1", "v")],
            &[],
        )]);
        assert_eq!(out, "");
    }

    fn engine_whole_set() -> &'static str {
        WHOLE_SET
    }

    #[test]
    fn the_diagnosis_leaves_the_metrics_alone_and_skips_resolved_cases() {
        let with = vec![diagnosed(
            "a",
            GitOutcome::Conflict,
            &[("toy.R14", "x")],
            &[],
        )];
        let mut without = with.clone();
        without[0].attribution.as_mut().unwrap().diagnosis = None;
        let (m1, m2) = (
            crate::metrics::compute(&with),
            crate::metrics::compute(&without),
        );
        assert_eq!(format!("{m1:?}"), format!("{m2:?}"));
        // No diagnosis: nothing printed. A resolved case is never listed.
        assert_eq!(section(without), "");
        let mut resolved = with;
        resolved[0].class = Class::ResolvedCorrect;
        assert_eq!(section(resolved), "");
    }

    #[test]
    fn cargo_agent_uses_the_cargo_format() {
        assert_eq!(format_of("cargo-agent"), "cargo");
        assert_eq!(format_of("uv"), "uv");
    }
}
