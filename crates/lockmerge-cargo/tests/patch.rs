//! ADR 0036: rule M2 accepts a git edge for a registry declaration that the
//! root manifest's `[patch.crates-io]` redirects, and several declarations of
//! one package with one source, in both branch orders.

use lockmerge_core::testkit::{Case, FakeManifests};
use lockmerge_core::{Context, Inputs, ManifestResult, Outcome, Report, Role};
use std::path::Path;

const GIT: &str = "https://github.com/nushell/reedline";
const SHA: &str = "8b5ba014b07ba2f7dd0d51b0f88bf26c67d55790";
const PATCH: &str = "[patch.crates-io]\n\
    reedline = { git = \"https://github.com/nushell/reedline\", branch = \"main\" }\n";
const WS_REEDLINE: &str = "reedline = \"0.47.0\"";
const DEPS: &str =
    "[dependencies]\nreedline = { workspace = true }\nutils = { workspace = true }\n";
const DEV: &str = "[dev-dependencies]\nutils = { path = \"../utils\" }\n";

fn case() -> Case {
    Case::load(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join(
            "../../tests/fixtures/rules/cargo/M2/accept-patched-git-and-repeated-declarations",
        ),
    )
    .unwrap()
}

/// The text of the manifests that the tests vary. Every input and the merged
/// result share it; only `app`'s added dependency differs.
#[derive(Clone)]
struct Texts {
    reedline: String,
    patch: String,
    /// `app`'s dependency tables, without the dependencies the branches add.
    deps: String,
    dev: String,
}

impl Default for Texts {
    fn default() -> Self {
        Self {
            reedline: WS_REEDLINE.into(),
            patch: PATCH.into(),
            deps: DEPS.into(),
            dev: DEV.into(),
        }
    }
}

impl Texts {
    fn root(&self) -> String {
        format!(
            "[workspace]\nmembers = [\"app\", \"c\", \"utils\"]\nresolver = \"2\"\n\n\
             [workspace.dependencies]\n{}\n\
             utils = {{ path = \"utils\", version = \"0.112.3\" }}\n\n{}",
            self.reedline, self.patch
        )
    }

    fn manifests(&self) -> FakeManifests {
        let package = |name: &str, version: &str, body: &str| {
            format!(
                "[package]\nname = \"{name}\"\nversion = \"{version}\"\nedition = \"2021\"\n\n{body}"
            )
        };
        let files = |added: &str| {
            [
                ("Cargo.toml", self.root()),
                (
                    "app/Cargo.toml",
                    package(
                        "app",
                        "0.1.0",
                        &format!("{}{added}\n{}", self.deps, self.dev),
                    ),
                ),
                (
                    "c/Cargo.toml",
                    package(
                        "c",
                        "0.1.0",
                        "[dependencies]\nitoa = \"1\"\nserde = \"1\"\n",
                    ),
                ),
                ("utils/Cargo.toml", package("utils", "0.112.3", "")),
            ]
        };
        let mut out = FakeManifests::new();
        for (path, text) in files("itoa = \"1\"\nserde = \"1\"\n") {
            out = out.with(path, ManifestResult::Merged(text.into_bytes()));
        }
        for (role, added) in [
            (Role::Base, ""),
            (Role::Ours, "itoa = \"1\"\n"),
            (Role::Theirs, "serde = \"1\"\n"),
        ] {
            for (path, text) in files(added) {
                out = out.with_side(role, path, text.as_bytes());
            }
        }
        out
    }

    fn case(&self) -> Case {
        let mut case = case();
        case.manifests = self.manifests();
        case
    }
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

/// Replaces `from` by `to` in the chosen lockfiles (and in the expected one).
fn edit(case: &mut Case, roles: &[Role], from: &str, to: &str) {
    let change = |bytes: &mut Vec<u8>| {
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(text.contains(from), "{from}");
        *bytes = text.replace(from, to).into_bytes();
    };
    for role in roles {
        change(match role {
            Role::Base => &mut case.base,
            Role::Ours => &mut case.ours,
            Role::Theirs => &mut case.theirs,
        });
    }
    if let Some(expected) = &mut case.expected {
        change(expected);
    }
}

const ALL: [Role; 3] = [Role::Base, Role::Ours, Role::Theirs];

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

fn assert_refused(case: Case, code: &str, detail: &str, what: &str) {
    for case in [case.swapped(), case] {
        let report = merge(&case);
        let Outcome::Refused(r) = &report.outcome else {
            panic!("{what}: merged");
        };
        assert_eq!(r.code.to_string(), code, "{what}: {:?}", r.facts);
        assert!(
            r.facts.iter().any(|(_, v)| v.contains(detail)),
            "{what}: {:?}",
            r.facts
        );
    }
}

const KIND: &str = "is not the kind of dependency";
const REQ: &str = "does not satisfy";
const SOURCES: &str = "declared with different sources";

#[test]
fn the_fixture_is_merged() {
    assert_merged(case(), "the fixture");
    assert_merged(Texts::default().case(), "the same manifests, built here");
}

#[test]
fn a_patch_that_names_the_edges_url_and_reference_is_accepted() {
    for (patch, locked) in [
        (
            format!("reedline = {{ git = \"{GIT}\", tag = \"v1\" }}"),
            "?tag=v1",
        ),
        (
            format!("reedline = {{ git = \"{GIT}\", rev = \"8b5ba01\" }}"),
            "?rev=8b5ba01",
        ),
        (format!("reedline = {{ git = \"{GIT}\" }}"), ""),
        (
            format!("fork = {{ package = \"reedline\", git = \"{GIT}\", branch = \"main\" }}"),
            "?branch=main",
        ),
    ] {
        let t = Texts {
            patch: format!("[patch.crates-io]\n{patch}\n"),
            ..Texts::default()
        };
        let mut case = t.case();
        edit(&mut case, &ALL, "?branch=main#", &format!("{locked}#"));
        assert_merged(case, &patch);
    }
}

#[test]
fn a_patch_that_does_not_name_the_edge_is_refused() {
    let other = "https://github.com/someone/reedline";
    for patch in [
        String::new(),
        format!("[patch.crates-io]\nreedline = {{ git = \"{other}\", branch = \"main\" }}\n"),
        format!("[patch.crates-io]\nreedline = {{ git = \"{GIT}.git\", branch = \"main\" }}\n"),
        format!("[patch.crates-io]\nreedline = {{ git = \"{GIT}\", branch = \"dev\" }}\n"),
        format!("[patch.crates-io]\nreedline = {{ git = \"{GIT}\", tag = \"main\" }}\n"),
        format!("[patch.crates-io]\nreedline = {{ git = \"{GIT}\", rev = \"{SHA}\" }}\n"),
        format!("[patch.crates-io]\nreedline = {{ git = \"{GIT}\" }}\n"),
        format!(
            "[patch.crates-io]\nreedline = {{ git = \"{GIT}\", branch = \"main\", tag = \"v1\" }}\n"
        ),
        // Keys the ADR does not speak of.
        format!(
            "[patch.crates-io]\nreedline = {{ git = \"{GIT}\", branch = \"main\", features = [\"x\"] }}\n"
        ),
        format!(
            "[patch.crates-io]\nreedline = {{ git = \"{GIT}\", branch = \"main\", version = \"0.47\" }}\n"
        ),
        // Another crate, and two entries for this one.
        format!("[patch.crates-io]\nother = {{ git = \"{GIT}\", branch = \"main\" }}\n"),
        format!(
            "[patch.crates-io]\nreedline = {{ package = \"other\", git = \"{GIT}\", branch = \"main\" }}\n"
        ),
        format!("{PATCH}fork = {{ package = \"reedline\", git = \"{other}\" }}\n"),
        // A patch of another registry.
        PATCH.replace("crates-io", "other-registry"),
        PATCH.replace("crates-io", &format!("\"{other}\"")),
    ] {
        let t = Texts {
            patch: patch.clone(),
            ..Texts::default()
        };
        assert_refused(t.case(), "cargo.R6", KIND, &patch);
    }
}

#[test]
fn a_patch_that_differs_between_the_sides_is_refused() {
    let dev = Texts {
        patch: PATCH.replace("main", "dev"),
        ..Texts::default()
    };
    for role in [Role::Ours, Role::Theirs] {
        for root in [
            dev.root(),
            Texts {
                patch: String::new(),
                ..Texts::default()
            }
            .root(),
        ] {
            let mut case = case();
            case.manifests =
                Texts::default()
                    .manifests()
                    .with_side(role, "Cargo.toml", root.as_bytes());
            assert_refused(
                case,
                "cargo.R6",
                "[patch] of the merged manifest differs",
                &root,
            );
        }
    }
}

#[test]
fn a_patched_entry_that_differs_between_the_inputs_is_refused() {
    let entry = format!("source = \"git+{GIT}?branch=main#{SHA}\"\n");
    let changed = format!("{entry}dependencies = [\n \"itoa\",\n]\n");
    let commit = SHA.replacen('8', "9", 1);
    for roles in [
        &[Role::Base][..],
        &[Role::Ours],
        &[Role::Theirs],
        &[Role::Ours, Role::Theirs],
    ] {
        let mut case = case();
        case.expected = None;
        edit(&mut case, roles, &entry, &changed);
        assert_refused(
            case,
            "cargo.R6",
            "the patched dependency reedline is not the same",
            &format!("dependencies differ in {roles:?}"),
        );
    }
    // Another commit is another id: the source-change rule refuses first.
    let mut case = case();
    case.expected = None;
    edit(&mut case, &[Role::Base], SHA, &commit);
    assert_refused(case, "cargo.R12", "git+", "another commit in base");
}

#[test]
fn a_patched_version_must_satisfy_the_declared_requirement() {
    let t = Texts {
        reedline: "reedline = \"0.48\"".into(),
        ..Texts::default()
    };
    assert_refused(t.case(), "cargo.R6", REQ, "0.48");
}

#[test]
fn repeated_declarations_that_the_edge_satisfies_are_accepted() {
    let version = "[dev-dependencies]\nutils = { path = \"../utils\", version = \"0.112\" }\n";
    let renamed = "[dev-dependencies]\nhelpers = { package = \"utils\", path = \"../utils\" }\n\
                   [build-dependencies]\nreedline = \">=0.40\"\n";
    for dev in [version, renamed] {
        let t = Texts {
            dev: dev.into(),
            ..Texts::default()
        };
        assert_merged(t.case(), dev);
    }
}

#[test]
fn repeated_declarations_with_an_unmet_requirement_are_refused() {
    let unix = "[target.'cfg(unix)'.dependencies]\n";
    for dev in [
        "[dev-dependencies]\nutils = { path = \"../utils\", version = \"0.113\" }\n".to_string(),
        format!("{DEV}reedline = \"0.48\"\n"),
        format!("{DEV}{unix}reedline = \"=0.46.0\"\n"),
    ] {
        let t = Texts {
            dev: dev.clone(),
            ..Texts::default()
        };
        assert_refused(t.case(), "cargo.R6", REQ, &dev);
    }
}

#[test]
fn repeated_declarations_with_different_sources_are_refused() {
    for line in [
        "utils = \"0.112.3\"".to_string(),
        "utils = { git = \"https://example.test/utils\" }".to_string(),
        "utils = { path = \"../c\" }".to_string(),
        format!("reedline = {{ git = \"{GIT}\", branch = \"main\" }}"),
    ] {
        let name = line.split(' ').next().unwrap();
        let t = Texts {
            dev: if name == "utils" {
                format!("[dev-dependencies]\n{line}\n")
            } else {
                format!("{DEV}{line}\n")
            },
            ..Texts::default()
        };
        assert_refused(t.case(), "cargo.R6", SOURCES, &line);
    }
}

#[test]
fn a_crate_with_two_versions_is_refused() {
    let t = Texts {
        dev: format!("{DEV}old = {{ package = \"reedline\", version = \"0.46\" }}\n"),
        ..Texts::default()
    };
    let mut case = t.case();
    case.expected = None;
    let second = "[[package]]\nname = \"reedline\"\nversion = \"0.46.0\"\n\
        source = \"registry+https://github.com/rust-lang/crates.io-index\"\n\
        checksum = \"ff6330b414273643bb5438ec974162bac75e85eff851a012e9b2ceaade96f3a8\"\n\n";
    let first = "[[package]]\nname = \"reedline\"\n";
    edit(&mut case, &ALL, first, &format!("{second}{first}"));
    edit(
        &mut case,
        &ALL,
        " \"reedline\",\n",
        " \"reedline 0.46.0\",\n \"reedline 0.47.0\",\n",
    );
    assert_refused(case, "cargo.R6", "several versions", "two versions");
}
