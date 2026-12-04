//! M1 as amended by ADR 0027: the higher version may lack a dependency its
//! index entry cannot produce, and only the dependents of the crate are
//! compared between the branches.

use lockmerge_core::testkit::{Case, FakeIndex};
use lockmerge_core::{Context, IndexCache, Inputs, ManifestResult, Outcome, Report, Role};
use std::path::{Path, PathBuf};

const PATH: &str = ".cache/3/l/log";
const DIR: &str = "index.crates.io-1949cf8c6b5b557f";

fn fixture(name: &str) -> Case {
    let dir: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/rules/cargo/M1")
        .join(name);
    Case::load(&dir).unwrap()
}

/// `log` 0.4.28 depends on `serde`; 0.4.34 (ours) and 0.4.30 (theirs) do not.
fn dropping() -> Case {
    fixture("accept-both-bumped-higher-drops-dev-dependency")
}

fn merge(case: &Case, index: Option<&dyn IndexCache>, swapped: bool) -> Report {
    let (ours, theirs, manifests) = if swapped {
        (&case.theirs, &case.ours, case.manifests.swapped())
    } else {
        (&case.ours, &case.theirs, case.manifests.clone())
    };
    let mut cx = Context::new(&manifests);
    if let Some(index) = index {
        cx = cx.with_index(index);
    }
    let inputs = Inputs {
        base: &case.base,
        ours,
        theirs,
        path: &case.path,
    };
    lockmerge_cargo::format().merge(&inputs, &cx).unwrap()
}

fn merged(case: &Case, index: Option<&dyn IndexCache>, expected: &[u8]) {
    for swapped in [false, true] {
        let report = merge(case, index, swapped);
        let Outcome::Clean(bytes) = report.outcome else {
            panic!("refused: {:?}", report.outcome);
        };
        assert_eq!(
            String::from_utf8(bytes.into_bytes()).unwrap(),
            String::from_utf8(expected.to_vec()).unwrap()
        );
    }
}

/// The code and the `detail` fact of the refusal, in both branch orders.
fn refused(case: &Case, index: Option<&dyn IndexCache>) -> (String, String) {
    let mut seen = Vec::new();
    for swapped in [false, true] {
        let report = merge(case, index, swapped);
        let Outcome::Refused(r) = report.outcome else {
            panic!("merged: {:?}", report.applied);
        };
        let detail = r
            .facts
            .iter()
            .find(|(k, _)| *k == "detail")
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        seen.push((r.code.to_string(), detail));
    }
    assert_eq!(seen[0], seen[1]);
    seen.remove(0)
}

/// [`refused`], for a detail that names the branch's side of the walk and so
/// may differ between the branch orders: the code and the first order's detail.
fn refused_by_either_branch(case: &Case, index: Option<&dyn IndexCache>) -> (String, String) {
    let mut seen = Vec::new();
    for swapped in [false, true] {
        let report = merge(case, index, swapped);
        let Outcome::Refused(r) = report.outcome else {
            panic!("merged: {:?}", report.applied);
        };
        let detail = r.facts.iter().find(|(k, _)| *k == "detail");
        seen.push((
            r.code.to_string(),
            detail.map_or(String::new(), |d| d.1.clone()),
        ));
    }
    assert_eq!(seen[0].0, seen[1].0);
    seen.remove(0)
}

fn entry(case: &Case) -> Vec<u8> {
    case.index.files(PATH).remove(0)
}

/// The cache file with `edit` applied to the JSON of the record of `version`.
fn edited(file: &[u8], version: &str, edit: impl Fn(&str) -> String) -> Vec<u8> {
    let mut pieces: Vec<Vec<u8>> = file.split(|&b| b == 0).map(<[u8]>::to_vec).collect();
    let at = pieces.iter().position(|p| p == version.as_bytes()).unwrap() + 1;
    let json = String::from_utf8(pieces[at].clone()).unwrap();
    let new = edit(&json);
    assert_ne!(json, new, "the edit changed nothing");
    pieces[at] = new.into_bytes();
    pieces.join(&0)
}

/// The cache file with `dep` as one more dependency of `version`.
fn with_dependency(file: &[u8], version: &str, dep: &str) -> Vec<u8> {
    edited(file, version, |json| {
        json.replacen("\"deps\":[", &format!("\"deps\":[{dep},"), 1)
    })
}

fn index_of(file: &[u8]) -> FakeIndex {
    FakeIndex::new().with(DIR, PATH, file)
}

/// The refusal of the dropping case with this index: R3 for the dependency.
fn refused_dropping(index: Option<&dyn IndexCache>) -> String {
    let (code, detail) = refused(&dropping(), index);
    assert_eq!(code, "cargo.R3");
    assert!(detail.contains("lacks the dependency serde"), "{detail}");
    detail
}

#[test]
fn a_dependency_the_higher_entry_names_only_for_development_may_be_dropped() {
    let case = dropping();
    merged(&case, Some(&case.index), case.expected.as_deref().unwrap());
}

#[test]
fn a_dependency_the_higher_entry_never_lists_may_be_dropped() {
    let case = dropping();
    let file = edited(&entry(&case), "0.4.34", |json| {
        json.replace("\"name\":\"serde\",", "\"name\":\"other\",")
    });
    merged(
        &case,
        Some(&index_of(&file)),
        case.expected.as_deref().unwrap(),
    );
}

/// Only the higher version's entry is asked.
#[test]
fn the_lower_entry_may_list_the_dropped_name() {
    let case = dropping();
    let file = with_dependency(&entry(&case), "0.4.30", r#"{"name":"serde"}"#);
    merged(
        &case,
        Some(&index_of(&file)),
        case.expected.as_deref().unwrap(),
    );
}

#[test]
fn a_name_the_higher_entry_lists_as_normal_or_build_is_refused() {
    let file = entry(&dropping());
    for dep in [
        r#"{"name":"serde","kind":"normal"}"#,
        r#"{"name":"serde","kind":"build"}"#,
        r#"{"name":"serde"}"#,
        r#"{"name":"serde","kind":null}"#,
        r#"{"name":"serde","optional":true}"#,
        r#"{"name":"serde","target":"cfg(any())"}"#,
        r#"{"name":"renamed","package":"serde"}"#,
        r#"{"name":"serde","package":"other"}"#,
    ] {
        let file = with_dependency(&file, "0.4.34", dep);
        let why = refused_dropping(Some(&index_of(&file)));
        assert!(why.contains("still lists"), "{dep}: {why}");
    }
}

/// A feature can only name a dependency the entry lists.
#[test]
fn a_name_listed_for_a_feature_is_refused() {
    let file = with_dependency(
        &entry(&dropping()),
        "0.4.34",
        r#"{"name":"serde","optional":true}"#,
    );
    let file = edited(&file, "0.4.34", |json| {
        json.replacen("\"features\":{", "\"features\":{\"x\":[\"dep:serde\"],", 1)
    });
    assert!(refused_dropping(Some(&index_of(&file))).contains("still lists"));
}

#[test]
fn a_missing_or_unreadable_entry_or_an_absent_cache_is_refused() {
    assert!(refused_dropping(None).contains("not available"));
    assert!(refused_dropping(Some(&FakeIndex::new())).contains("no index entry"));
    let file = entry(&dropping());
    let other_sum = edited(&file, "0.4.34", |j| {
        j.replace("\"cksum\":\"f9f8", "\"cksum\":\"0000")
    });
    assert!(refused_dropping(Some(&index_of(&other_sum))).contains("no index entry"));
    let mut truncated = file.clone();
    truncated.pop();
    assert!(refused_dropping(Some(&index_of(&truncated))).contains("no index entry"));
    let unknown_kind = with_dependency(&file, "0.4.34", r#"{"name":"a","kind":"other"}"#);
    assert!(refused_dropping(Some(&index_of(&unknown_kind))).contains("is not read"));
}

/// Both lower entries also depend on `cfg-if`, which the higher one lacks and
/// whose name sorts before `serde`: every missing name must pass. `serde_core`
/// keeps `cfg-if` reachable.
#[test]
fn one_listed_name_among_several_dropped_is_refused() {
    const CFG_IF: &str = "[[package]]\nname = \"cfg-if\"\nversion = \"1.0.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\nchecksum = \"baf1de4339761588bc0619e3cbc0120ee582ebb74b53b4efbf79117bd2da40fd\"\n\n";
    let mut case = dropping();
    let change = |lock: &[u8], from: &str, to: &str| {
        let text = String::from_utf8(lock.to_vec()).unwrap();
        assert!(text.contains(from), "{text}");
        text.replacen(from, to, 1).into_bytes()
    };
    let with_cfg_if = |lock: &[u8]| {
        let app = "[[package]]\nname = \"log\"";
        let lock = change(lock, app, &format!("{CFG_IF}{app}"));
        let mut text = String::from_utf8(lock).unwrap();
        // The last package, `serde_core`, gains the dependency.
        text.push_str("dependencies = [\n \"cfg-if\",\n]\n");
        text.into_bytes()
    };
    let log_needs_cfg_if = |lock: &[u8], dep: &str| {
        let from = format!(" \"{dep}\",\n]\n\n[[package]]\nname = \"serde\"\n");
        change(lock, &from, &format!(" \"cfg-if\",\n{from}"))
    };
    let expected = with_cfg_if(case.expected.as_deref().unwrap());
    case.base = log_needs_cfg_if(&with_cfg_if(&case.base), "serde");
    case.theirs = log_needs_cfg_if(&with_cfg_if(&case.theirs), "serde_core");
    case.ours = with_cfg_if(&case.ours);
    merged(&case, Some(&case.index), &expected);

    let file = with_dependency(&entry(&case), "0.4.34", r#"{"name":"cfg-if"}"#);
    let (code, detail) = refused(&case, Some(&index_of(&file)));
    assert_eq!(code, "cargo.R3");
    assert!(detail.contains("dependency cfg-if"), "{detail}");
}

// Only dependents are compared (ADR 0027), and other differences must come
// from the higher side (ADR 0031). Each case below starts from the M1 accept
// fixture, where both branches bump `serde`, and adds registry packages below
// `itoa`, which has no edge into `serde`.

/// A lockfile of the fixture's workspace: its path packages and the registry
/// packages given as (name, version, dependencies).
fn workspace_lock(registry: &[(&str, &str, &[&str])]) -> Vec<u8> {
    let mut packages: Vec<(&str, &str, bool, &[&str])> = vec![
        ("app", "0.1.0", false, &["itoa", "wrapper"]),
        ("cli", "0.1.0", false, &["serde"]),
        ("tool", "0.1.0", false, &[]),
    ];
    packages.extend(registry.iter().map(|&(n, v, d)| (n, v, true, d)));
    packages.sort_by_key(|p| (p.0, p.1));
    let mut s = String::from(
        "# This file is automatically @generated by Cargo.\n# It is not intended for manual editing.\nversion = 3\n",
    );
    for (name, version, is_registry, deps) in packages {
        s.push_str(&format!(
            "\n[[package]]\nname = \"{name}\"\nversion = \"{version}\"\n"
        ));
        if is_registry {
            // One synthetic checksum per id.
            let sum: String = format!("{name}{version}")
                .bytes()
                .map(|b| format!("{b:02x}"))
                .collect();
            s.push_str(&format!(
                "source = \"registry+https://github.com/rust-lang/crates.io-index\"\nchecksum = \"{sum:0<64.64}\"\n"
            ));
        }
        if !deps.is_empty() {
            s.push_str("dependencies = [\n");
            for d in deps {
                s.push_str(&format!(" \"{d}\",\n"));
            }
            s.push_str("]\n");
        }
    }
    s.into_bytes()
}

type Registry<'a> = Vec<(&'a str, &'a str, &'a [&'a str])>;

/// The case with these base, ours and theirs registry packages.
fn graph(base: &Registry, ours: &Registry, theirs: &Registry) -> Case {
    let mut case = fixture("accept-both-bumped-higher-kept");
    case.base = workspace_lock(base);
    case.ours = workspace_lock(ours);
    case.theirs = workspace_lock(theirs);
    case
}

/// `itoa`, which depends on `ryu` of `version`, `serde` of `serde`, and
/// `wrapper`, which depends on `serde`.
fn chain<'a>(serde: &'a str, ryu: &'a str) -> Registry<'a> {
    vec![
        ("itoa", "1.0.0", &["ryu"]),
        ("ryu", ryu, &[]),
        ("serde", serde, &[]),
        ("wrapper", "1.0.0", &["serde"]),
    ]
}

/// Theirs, which has the higher `serde`, also bumps `ryu`, so `itoa` differs between the branches in an edge
/// that is not into `serde`. The per-id rules accept that move.
#[test]
fn a_package_that_is_not_a_dependent_may_differ_between_the_branches() {
    let case = graph(
        &chain("1.0.100", "1.0.0"),
        &chain("1.0.101", "1.0.0"),
        &chain("1.0.102", "1.0.1"),
    );
    merged(&case, None, &workspace_lock(&chain("1.0.102", "1.0.1")));
}

/// The same bump of `ryu` on the branch with the lower `serde`: no branch
/// resolved it together with the higher one.
#[test]
fn another_change_of_the_lower_side_is_refused() {
    let case = graph(
        &chain("1.0.100", "1.0.0"),
        &chain("1.0.101", "1.0.1"),
        &chain("1.0.102", "1.0.0"),
    );
    let (code, detail) = refused(&case, None);
    assert_eq!(code, "cargo.R3");
    assert!(detail.contains("other packages differ"), "{detail}");
}

/// Both branches bump `ryu` alike, and only the higher side moves `memchr`,
/// below another package.
#[test]
fn a_change_both_sides_made_does_not_count_against_the_lower_side() {
    let with = |serde, ryu, memchr| {
        let mut r = chain(serde, ryu);
        r.insert(0, ("fnv", "1.0.0", &["memchr"]));
        r.insert(2, ("memchr", memchr, &[]));
        r[1] = ("itoa", "1.0.0", &["fnv", "ryu"]);
        r
    };
    let ours = with("1.0.101", "1.0.1", "1.0.0");
    let theirs = with("1.0.102", "1.0.1", "1.0.1");
    let case = graph(&with("1.0.100", "1.0.0", "1.0.0"), &ours, &theirs);
    merged(&case, None, &workspace_lock(&theirs));
}

/// The weak-feature fixture with `b` bumped by theirs alone, so that only `a`
/// is bumped by both: `a` 1.0.2 (ours) requests `bridge`'s weak feature and
/// `b` 1.0.2 (theirs) enables the dependency it applies to.
#[test]
fn a_weak_feature_met_by_a_one_sided_bump_is_refused() {
    let mut case = fixture("refuse-weak-feature-met-across-branches");
    let text = String::from_utf8(case.ours.clone()).unwrap();
    let base = String::from_utf8(case.base.clone()).unwrap();
    let block = |lock: &str| {
        let from = lock.find("[[package]]\nname = \"b\"\n").unwrap();
        let to = from + lock[from..].find("\n\n").unwrap();
        lock[from..to].to_string()
    };
    case.ours = text.replace(&block(&text), &block(&base)).into_bytes();
    assert_ne!(case.ours, text.into_bytes());
    let (code, detail) = refused(&case, Some(&case.index));
    assert_eq!(code, "cargo.R3");
    assert!(detail.contains("other packages differ"), "{detail}");
}

fn withdrawing() -> Case {
    fixture("refuse-lower-side-withdraws-a-request")
}

/// The branch with the lower `a` removes `server`, which requested what made
/// the other branch's `store` need `codec`.
#[test]
fn a_package_removed_by_the_lower_side_is_refused() {
    let (code, detail) = refused(&withdrawing(), None);
    assert_eq!(code, "cargo.R3");
    assert!(detail.contains("removed app"), "{detail}");
}

/// The text with the first `from` replaced by `to`.
fn without(lock: &[u8], from: &str, to: &str) -> Vec<u8> {
    let text = String::from_utf8(lock.to_vec()).unwrap();
    assert!(text.contains(from), "{text}");
    text.replacen(from, to, 1).into_bytes()
}

/// `app/Cargo.toml` of the withdrawal fixture with `server` declared (base's)
/// and without (theirs').
const WITH_SERVER: &str = include_str!(
    "../../../tests/fixtures/rules/cargo/M1/refuse-lower-side-withdraws-a-request/sides/base/app/Cargo.toml"
);
const WITHOUT_SERVER: &str = include_str!(
    "../../../tests/fixtures/rules/cargo/M1/refuse-lower-side-withdraws-a-request/sides/theirs/app/Cargo.toml"
);

/// Both branches remove `server`: the higher side was resolved without it, so
/// M1 does not refuse. ADR 0030 does: the higher side moved `store`, which the
/// removed request reached, to a version the other branch lacks.
#[test]
fn a_removal_the_higher_side_made_too_passes_m1_and_is_refused_for_features() {
    let mut case = withdrawing();
    let lock = without(&case.ours, " \"server\",\n", "");
    let text = String::from_utf8(lock).unwrap();
    let from = text.find("[[package]]\nname = \"server\"").unwrap();
    let to = text.find("[[package]]\nname = \"store\"").unwrap();
    case.ours = format!("{}{}", &text[..from], &text[to..]).into_bytes();
    // Theirs' manifest, without `server`, is ours' and the merged one too.
    let app = WITHOUT_SERVER.to_string();
    case.manifests = case
        .manifests
        .clone()
        .with("app/Cargo.toml", ManifestResult::Merged(app.clone().into()))
        .with_side(Role::Ours, "app/Cargo.toml", app.as_bytes());
    let (code, detail) = refused_by_either_branch(&case, None);
    assert_eq!(code, "cargo.FEATURES", "{detail}");
    assert!(detail.contains("stopped asking"), "{detail}");
}

/// The lower side removes a declaration with a feature selection that leaves
/// every lockfile edge in place.
#[test]
fn a_declaration_removed_by_the_lower_side_is_refused() {
    let mut case = withdrawing();
    // `server` stays: take the removal out of theirs, so that only a
    // manifest declaration differs.
    let base = String::from_utf8(case.base.clone()).unwrap();
    case.theirs = base
        .replacen("version = \"1.0.0\"", "version = \"1.0.1\"", 1)
        .into_bytes();
    let plain = WITH_SERVER;
    let with_dev = format!(
        "{plain}\n[dev-dependencies]\nclient = {{ version = \"1\", features = [\"extra\"] }}\n"
    );
    let manifests = |merged: &str| {
        case.manifests
            .clone()
            .with("app/Cargo.toml", ManifestResult::Merged(merged.into()))
            .with_side(Role::Base, "app/Cargo.toml", with_dev.as_bytes())
            .with_side(Role::Ours, "app/Cargo.toml", with_dev.as_bytes())
            .with_side(Role::Theirs, "app/Cargo.toml", plain.as_bytes())
    };
    let (removed, kept) = (manifests(plain), manifests(&with_dev));
    case.manifests = removed;
    // `refused` swaps the branches and their manifests together.
    let (code, detail) = refused(&case, None);
    assert_eq!(code, "cargo.R3");
    assert!(detail.contains("declaration of client"), "{detail}");

    // The same with the declaration kept on both branches.
    case.manifests = kept.with_side(Role::Theirs, "app/Cargo.toml", with_dev.as_bytes());
    merged(&case, None, &case.ours.clone());
}

#[test]
fn a_dependent_that_differs_in_more_than_the_crate_is_refused() {
    let with = |serde, ryu| {
        let mut r = chain(serde, ryu);
        r[3] = ("wrapper", "1.0.0", &["ryu", "serde"]);
        r
    };
    let case = graph(
        &with("1.0.100", "1.0.0"),
        &with("1.0.101", "1.0.1"),
        &with("1.0.102", "1.0.0"),
    );
    let (code, detail) = refused(&case, None);
    assert_eq!(code, "cargo.R3");
    assert_eq!(
        detail,
        format!(
            "{} differs in more than serde",
            "wrapper 1.0.0 (registry+https://github.com/rust-lang/crates.io-index)"
        )
    );
}

#[test]
fn a_package_both_branches_changed_differently_is_refused() {
    let below = |serde, deps: &'static [&'static str]| -> Registry<'static> {
        vec![
            ("itoa", "1.0.0", deps),
            ("memchr", "1.0.0", &[]),
            ("ryu", "1.0.0", &[]),
            ("serde", serde, &[]),
            ("wrapper", "1.0.0", &["memchr", "ryu", "serde"]),
        ]
    };
    // `wrapper` is the same on both branches but for its edge into `serde`.
    let case = graph(
        &below("1.0.100", &[]),
        &below("1.0.101", &["ryu"]),
        &below("1.0.102", &["memchr"]),
    );
    let (code, _) = refused(&case, None);
    assert_eq!(code, "cargo.R3");
}

/// The higher side moves `itoa` from one locked `ryu` to the other (the al-28
/// shape): no move of `ryu` explains it.
#[test]
fn a_target_change_without_a_move_of_its_crate_is_refused() {
    let both = |serde, itoa_ryu: &'static [&'static str]| -> Registry<'static> {
        vec![
            ("itoa", "1.0.0", itoa_ryu),
            ("ryu", "0.9.0", &[]),
            ("ryu", "1.0.0", &[]),
            ("serde", serde, &[]),
            ("wrapper", "1.0.0", &["ryu 0.9.0", "ryu 1.0.0", "serde"]),
        ]
    };
    let case = graph(
        &both("1.0.100", &["ryu 1.0.0"]),
        &both("1.0.101", &["ryu 1.0.0"]),
        &both("1.0.102", &["ryu 0.9.0"]),
    );
    let (code, detail) = refused(&case, None);
    assert_eq!(code, "cargo.R14", "{detail}");
}
