//! Rule F's exception (ADR 0024, amended by ADR 0027): a one-sided bump may
//! drop a dependency that the new version's index entry never lists, other
//! than as a development dependency. Each variant starts from the F accept
//! fixture, where `fastrand` 2.0.0 drops `instant`.

use lockmerge_core::testkit::{Case, FakeIndex};
use lockmerge_core::{Context, IndexCache, Inputs, Outcome, Report};
use std::path::{Path, PathBuf};

const PATH: &str = ".cache/fa/st/fastrand";
const DIR: &str = "index.crates.io-1949cf8c6b5b557f";

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/rules/cargo/F")
        .join(name)
}

fn accept() -> Case {
    Case::load(&fixture("accept-bump-drops-dependency-never-listed")).unwrap()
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

/// The accept fixture's cache file, as bytes.
fn entry(case: &Case) -> Vec<u8> {
    case.index.files(PATH).remove(0)
}

/// The cache file with `edit` applied to the JSON of the 2.0.0 record.
fn edited(file: &[u8], edit: impl Fn(&str) -> String) -> Vec<u8> {
    let mut pieces: Vec<Vec<u8>> = file.split(|&b| b == 0).map(<[u8]>::to_vec).collect();
    let at = pieces.iter().position(|p| p == b"2.0.0").unwrap() + 1;
    let json = String::from_utf8(pieces[at].clone()).unwrap();
    let new = edit(&json);
    assert_ne!(json, new, "the edit changed nothing");
    pieces[at] = new.into_bytes();
    pieces.join(&0)
}

/// The cache file with `dep` as one more dependency of 2.0.0.
fn with_dependency(file: &[u8], dep: &str) -> Vec<u8> {
    edited(file, |json| {
        json.replacen("\"deps\":[", &format!("\"deps\":[{dep},"), 1)
    })
}

/// Merges in both branch orders with one cache file and returns the reason of
/// the refusal, which must be `FEATURES`.
fn refused(index: Option<&dyn IndexCache>) -> String {
    let case = accept();
    let mut reasons = Vec::new();
    for swapped in [false, true] {
        let report = merge(&case, index, swapped);
        let Outcome::Refused(r) = report.outcome else {
            panic!("merged: {:?}", report.applied);
        };
        assert_eq!(r.code.to_string(), "cargo.FEATURES");
        let fact = |key: &str| {
            r.facts
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.clone())
        };
        assert!(
            fact("detail").is_some_and(|d| d.contains("lacks the dependency")),
            "{:?}",
            r.facts
        );
        reasons.push(fact("index").expect("the refusal says what the index showed"));
    }
    assert_eq!(reasons[0], reasons[1]);
    reasons.remove(0)
}

fn refused_with(files: &[Vec<u8>]) -> String {
    let mut index = FakeIndex::new();
    for (i, f) in files.iter().enumerate() {
        index = index.with(&format!("dir{i}"), PATH, f);
    }
    refused(Some(&index))
}

#[test]
fn a_dependency_the_new_entry_never_lists_may_be_dropped_on_either_side() {
    let case = accept();
    for swapped in [false, true] {
        let report = merge(&case, Some(&case.index), swapped);
        let Outcome::Clean(bytes) = report.outcome else {
            panic!("refused: {:?}", report.outcome);
        };
        assert_eq!(Some(bytes.into_bytes()), case.expected);
    }
}

#[test]
fn another_directory_without_a_readable_file_does_not_matter() {
    let case = accept();
    let index = FakeIndex::new()
        .with("a-old-format", PATH, b"\x01old")
        .with(DIR, PATH, &entry(&case));
    let report = merge(&case, Some(&index), false);
    assert!(matches!(report.outcome, Outcome::Clean(_)));
}

#[test]
fn a_name_the_new_entry_still_lists_in_any_form_is_refused() {
    let file = entry(&accept());
    for (what, dep) in [
        ("normal", r#"{"name":"instant","kind":"normal"}"#),
        ("optional", r#"{"name":"instant","optional":true}"#),
        (
            "target-specific",
            r#"{"name":"instant","target":"cfg(unix)"}"#,
        ),
        ("a null kind", r#"{"name":"instant","kind":null}"#),
        ("build", r#"{"name":"instant","kind":"build"}"#),
        (
            "a target that never matches",
            r#"{"name":"instant","target":"cfg(any())"}"#,
        ),
        (
            "renamed from the name, as a build dependency",
            r#"{"name":"clock","package":"instant","kind":"build"}"#,
        ),
        (
            "renamed from the name",
            r#"{"name":"clock","package":"instant"}"#,
        ),
        (
            "an alias of the name",
            r#"{"name":"instant","package":"web-time"}"#,
        ),
        ("another letter case", r#"{"name":"Instant"}"#),
    ] {
        let why = refused_with(&[with_dependency(&file, dep)]);
        assert!(why.contains("still lists"), "{what}: {why}");
    }
}

#[test]
fn a_name_listed_only_as_a_development_dependency_may_be_dropped() {
    let case = accept();
    for dep in [
        r#"{"name":"instant","kind":"dev"}"#,
        r#"{"name":"instant","kind":"dev","optional":true,"target":"cfg(unix)"}"#,
        r#"{"name":"clock","package":"instant","kind":"dev"}"#,
    ] {
        let index = FakeIndex::new().with(DIR, PATH, &with_dependency(&entry(&case), dep));
        for swapped in [false, true] {
            let report = merge(&case, Some(&index), swapped);
            let Outcome::Clean(bytes) = report.outcome else {
                panic!("{dep}: {:?}", report.outcome);
            };
            assert_eq!(Some(bytes.into_bytes()), case.expected, "{dep}");
        }
    }
}

/// A feature can only name a dependency the entry lists.
#[test]
fn a_name_listed_for_a_feature_is_refused() {
    let file = with_dependency(&entry(&accept()), r#"{"name":"instant","optional":true}"#);
    let file = edited(&file, |json| {
        json.replacen(
            "\"features\":{",
            "\"features\":{\"clock\":[\"dep:instant\"],",
            1,
        )
    });
    assert!(refused_with(&[file]).contains("still lists"));
}

#[test]
fn one_directory_that_lists_the_name_is_enough_to_refuse() {
    let file = entry(&accept());
    let listing = with_dependency(&file, r#"{"name":"instant"}"#);
    for files in [[file.clone(), listing.clone()], [listing, file]] {
        assert!(refused_with(&files).contains("still lists"));
    }
}

#[test]
fn a_missing_entry_is_refused() {
    assert!(refused(None).contains("not available"));
    assert!(refused_with(&[]).contains("no index entry"));
    let file = entry(&accept());
    // No record of the version, and a record with another checksum or name.
    for other in [
        edited(&file, |j| j.replace("\"cksum\":\"6999", "\"cksum\":\"0000")),
        edited(&file, |j| {
            j.replace("\"name\":\"fastrand\"", "\"name\":\"other\"")
        }),
    ] {
        assert!(refused_with(&[other]).contains("no index entry"));
    }
}

#[test]
fn an_unreadable_file_or_record_is_refused() {
    let file = entry(&accept());
    let mut truncated = file.clone();
    truncated.pop();
    let mut header = file.clone();
    header[0] = 4;
    let broken = edited(&file, |j| j[..j.len() - 1].to_string());
    for bad in [truncated, header, broken] {
        assert!(refused_with(&[bad]).contains("no index entry"));
    }
}

#[test]
fn dependencies_that_are_not_read_exactly_are_refused() {
    let file = entry(&accept());
    let mut bad = vec![edited(&file, |j| j.replacen("\"deps\":", "\"was\":", 1))];
    for dep in [
        "\"instant\"",
        "{}",
        r#"{"name":1}"#,
        r#"{"name":""}"#,
        r#"{"name":"a","package":1}"#,
        r#"{"name":"a","package":""}"#,
        r#"{"name":"a","kind":"proc-macro"}"#,
        r#"{"name":"a","kind":"Dev"}"#,
        r#"{"name":"a","kind":""}"#,
        r#"{"name":"a","kind":1}"#,
        // A development dependency is ignored only once it is read exactly.
        r#"{"kind":"dev"}"#,
        r#"{"name":"a","package":1,"kind":"dev"}"#,
    ] {
        bad.push(with_dependency(&file, dep));
    }
    for b in bad {
        // Also beside a readable directory: every matching record must be read.
        for files in [vec![b.clone()], vec![file.clone(), b]] {
            let why = refused_with(&files);
            assert!(why.contains("is not read"), "{why}");
        }
    }
}

/// Every dropped name must pass, not only the first.
#[test]
fn one_listed_name_among_several_dropped_is_refused() {
    let mut case = accept();
    // Base's `fastrand` also depends on `cfg-if`, which sorts before
    // `instant`.
    let with_cfg_if = |lock: &[u8]| {
        let text = String::from_utf8(lock.to_vec()).unwrap();
        let new = text.replace(" \"instant\",\n]", " \"cfg-if\",\n \"instant\",\n]");
        assert_ne!(text, new);
        new.into_bytes()
    };
    case.base = with_cfg_if(&case.base);
    case.theirs = with_cfg_if(&case.theirs);
    let file = entry(&case);
    let report = merge(&case, Some(&case.index), false);
    assert!(matches!(report.outcome, Outcome::Clean(_)), "{report:?}");

    let index = FakeIndex::new().with(DIR, PATH, &with_dependency(&file, r#"{"name":"instant"}"#));
    let Outcome::Refused(r) = merge(&case, Some(&index), false).outcome else {
        panic!("merged");
    };
    assert!(
        r.facts
            .iter()
            .any(|(k, v)| *k == "index" && v.contains("dependency instant")),
        "{:?}",
        r.facts
    );
}
