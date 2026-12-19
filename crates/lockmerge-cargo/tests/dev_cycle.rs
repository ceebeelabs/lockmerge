//! ADR 0035: the cycle check of rule M2 leaves out the edges a path package's
//! merged manifest declares only as dev-dependencies, in both branch orders.

use lockmerge_core::testkit::{Case, FakeManifests};
use lockmerge_core::{Context, Inputs, ManifestResult, Outcome, Report, Role};
use std::path::Path;

const DEV: &str = "[dev-dependencies]\na = { path = \"../a\" }\n";
const NORMAL: &str = "[dependencies]\na = { path = \"../a\" }\n";

fn case() -> Case {
    Case::load(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/rules/cargo/M2/accept-dev-dependency-cycle"),
    )
    .unwrap()
}

fn manifest(name: &str, body: &str) -> String {
    format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n{body}")
}

/// The manifests of the fixture, with `b`'s dependency tables replaced by
/// `tables` in the merged manifest and in every input.
fn manifests(tables: &str) -> FakeManifests {
    let root = "[workspace]\nmembers = [\"a\", \"b\", \"c\"]\nresolver = \"2\"\n\
                [workspace.dependencies]\na = { path = \"a\" }\n";
    let a = |extra: &str| {
        manifest(
            "a",
            &format!("[dependencies]\nb = {{ path = \"../b\" }}\n{extra}"),
        )
    };
    let c = manifest("c", "[dependencies]\nitoa = \"1\"\nserde = \"1\"\n");
    let files = |extra: &str| {
        [
            ("Cargo.toml", root.to_string()),
            ("a/Cargo.toml", a(extra)),
            ("b/Cargo.toml", manifest("b", tables)),
            ("c/Cargo.toml", c.clone()),
        ]
    };
    let mut out = FakeManifests::new();
    for (path, text) in files("itoa = \"1\"\nserde = \"1\"\n") {
        out = out.with(path, ManifestResult::Merged(text.into_bytes()));
    }
    for (role, extra) in [
        (Role::Base, ""),
        (Role::Ours, "itoa = \"1\"\n"),
        (Role::Theirs, "serde = \"1\"\n"),
    ] {
        for (path, text) in files(extra) {
            out = out.with_side(role, path, text.as_bytes());
        }
    }
    out
}

fn merge(case: &Case) -> Report {
    lockmerge_cargo::format()
        .merge(
            &Inputs {
                base: &case.base,
                ours: &case.ours,
                theirs: &case.theirs,
                path: &case.path,
            },
            &Context::new(&case.manifests),
        )
        .unwrap()
}

fn assert_merged(case: Case, what: &str) {
    for case in [case.swapped(), case] {
        let report = merge(&case);
        let Outcome::Clean(clean) = &report.outcome else {
            panic!("{what}: refused: {report:?}");
        };
        assert_eq!(Some(clean.bytes()), case.expected.as_deref(), "{what}");
        assert!(
            report.applied.iter().any(|a| a.rule == "cargo.M2"),
            "{what}"
        );
    }
}

fn assert_cycle(case: Case, what: &str) {
    for case in [case.swapped(), case] {
        let report = merge(&case);
        let Outcome::Refused(r) = &report.outcome else {
            panic!("{what}: merged");
        };
        assert_eq!(r.code.to_string(), "cargo.R6", "{what}");
        assert!(
            r.facts.iter().any(|(_, v)| v.contains("dependency cycle")),
            "{what}: {:?}",
            r.facts
        );
    }
}

#[test]
fn a_cycle_through_a_dev_dependency_is_merged() {
    assert_merged(case(), "the fixture");
    for tables in [
        DEV,
        "[target.'cfg(unix)'.dev-dependencies]\na = { path = \"../a\" }\n",
        "[dev-dependencies]\nrenamed = { package = \"a\", path = \"../a\" }\n",
        "[dev-dependencies]\na = { workspace = true }\n",
        "[dev-dependencies]\na = { path = \"../a\" }\n\
         [target.'cfg(unix)'.dev-dependencies]\na = { path = \"../a\" }\n",
    ] {
        let mut case = case();
        case.manifests = manifests(tables);
        assert_merged(case, tables);
    }
}

#[test]
fn a_cycle_through_a_normal_or_build_dependency_is_refused() {
    let build = "[build-dependencies]\na = { path = \"../a\" }\n";
    let unix = "[target.'cfg(unix)'";
    for tables in [
        // Not declared at all, though the lockfiles have the edge.
        String::new(),
        NORMAL.to_string(),
        build.to_string(),
        "[dependencies]\na = { path = \"../a\", optional = true }\n".to_string(),
        format!("{unix}.dependencies]\na = {{ path = \"../a\" }}\n"),
        format!("{unix}.build-dependencies]\na = {{ path = \"../a\" }}\n"),
        // Declared both as a dev and as a normal or build dependency.
        format!("{DEV}{NORMAL}"),
        format!("{DEV}{build}"),
        format!("{DEV}{unix}.dependencies]\na = {{ path = \"../a\" }}\n"),
        format!("{DEV}{unix}.build-dependencies]\na = {{ path = \"../a\" }}\n"),
    ] {
        let mut case = case();
        case.manifests = manifests(&tables);
        assert_cycle(case, &tables);
    }
}

#[test]
fn a_cycle_is_refused_when_the_merged_manifest_is_not_read() {
    let mut case = case();
    case.manifests = manifests(DEV).with("b/Cargo.toml", ManifestResult::Conflict);
    assert_cycle(case, "b's text merge conflicts");
    let mut case = self::case();
    case.manifests = FakeManifests::new();
    assert_cycle(case, "no manifests");
}

/// Registry and git packages have no manifest here: their edges are all
/// followed, so an edge from `itoa` back to `a` (as `[patch]` can make) counts.
#[test]
fn a_cycle_through_a_registry_or_git_package_is_refused() {
    let entry = "name = \"itoa\"\nversion = \"1.0.0\"\n\
                 source = \"registry+https://github.com/rust-lang/crates.io-index\"\n\
                 checksum = \"0fee7289649b4db764ac7d7a27001c23f823d1fa0d1d33d029830c4ff6c29841\"\n";
    let git = "name = \"itoa\"\nversion = \"1.0.0\"\n\
               source = \"git+https://example.test/itoa#0123456789012345678901234567890123456789\"\n";
    for replacement in [entry, git] {
        let mut case = case();
        let edit = |bytes: &mut Vec<u8>| {
            let text = String::from_utf8(bytes.clone()).unwrap();
            assert!(text.contains(entry));
            let new = format!("{replacement}dependencies = [\n \"a\",\n]\n");
            *bytes = text.replace(entry, &new).into_bytes();
        };
        edit(&mut case.base);
        edit(&mut case.ours);
        edit(&mut case.theirs);
        assert_cycle(case, replacement);
    }
}
