//! Rule M5 (ADR 0026): when each branch adds a different compatible version of
//! a crate base lacks, the higher one is kept. Every case here is the accept
//! fixture with one change, and runs in both branch orders.
//!
//! In the fixture ours adds `sha2` 0.11.1 (with `digest` 0.11.3) and theirs
//! adds `md-5` 0.11.0 (with `digest` 0.11.2) to the member `app`.

use lockmerge_core::testkit::{Case, FakeIndex, FakeManifests};
use lockmerge_core::{Context, IndexCache, Inputs, ManifestResult, Outcome, Report, Role};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const DIR: &str = "index.crates.io-1949cf8c6b5b557f";
const REG: &str = "registry+https://github.com/rust-lang/crates.io-index";
const GIT: &str = "git+https://example.com/g.git#0123456789012345678901234567890123456789";

const DIGEST: &str = "di/ge/digest";
const MD5: &str = "md/-5/md-5";
const SHA2: &str = "sh/a2/sha2";

fn fixture() -> Case {
    let dir: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/rules/cargo/M5/accept-higher-of-two-added-versions");
    Case::load(&dir).unwrap()
}

/// A lockfile's header and its package blocks by (name, version).
#[derive(Clone)]
struct Lk {
    head: String,
    packages: BTreeMap<(String, String), String>,
}

impl Lk {
    fn read(bytes: &[u8]) -> Lk {
        let text = String::from_utf8(bytes.to_vec()).unwrap();
        let (head, rest) = text.split_once("[[package]]").unwrap();
        let mut lock = Lk {
            head: head.to_string(),
            packages: BTreeMap::new(),
        };
        for block in format!("[[package]]{rest}").trim_end().split("\n\n") {
            lock.insert(block);
        }
        lock
    }

    fn insert(&mut self, block: &str) {
        let field = |key: &str| {
            let from = block.find(&format!("\n{key} = \"")).unwrap() + key.len() + 5;
            block[from..].split('"').next().unwrap().to_string()
        };
        self.packages
            .insert((field("name"), field("version")), block.to_string());
    }

    /// Adds or replaces a package. `source` empty means a path package.
    fn put(&mut self, name: &str, version: &str, source: &str, deps: &[&str]) {
        let mut block = format!("[[package]]\nname = \"{name}\"\nversion = \"{version}\"");
        if !source.is_empty() {
            block.push_str(&format!("\nsource = \"{source}\""));
            if source == REG {
                block.push_str(&format!("\nchecksum = \"{}\"", sum(name, version)));
            }
        }
        if !deps.is_empty() {
            let list: String = deps.iter().map(|d| format!(" \"{d}\",\n")).collect();
            block.push_str(&format!("\ndependencies = [\n{list}]"));
        }
        self.insert(&block);
    }

    fn remove(&mut self, name: &str, version: &str) -> String {
        self.packages
            .remove(&(name.into(), version.into()))
            .unwrap()
    }

    /// Replaces `from` in the block of `name`.
    fn edit(&mut self, name: &str, from: &str, to: &str) {
        let (_, block) = self.packages.iter_mut().find(|(k, _)| k.0 == name).unwrap();
        assert!(block.contains(from), "{block}");
        *block = block.replacen(from, to, 1);
    }

    fn bytes(&self) -> Vec<u8> {
        let blocks: Vec<&str> = self.packages.values().map(String::as_str).collect();
        format!("{}{}\n", self.head, blocks.join("\n\n")).into_bytes()
    }
}

/// A synthetic checksum, one per id.
fn sum(name: &str, version: &str) -> String {
    let hex: String = format!("{name}{version}")
        .bytes()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("{hex:0<64.64}")
}

/// A one-record cache file.
fn entry_file(name: &str, version: &str, deps: &str) -> Vec<u8> {
    let json = format!(
        "{{\"name\":\"{name}\",\"vers\":\"{version}\",\"cksum\":\"{}\",\"deps\":[{deps}],\"features\":{{}}}}",
        sum(name, version)
    );
    let mut out = vec![3, 2, 0, 0, 0];
    for piece in ["etag: x", version, &json] {
        out.extend_from_slice(piece.as_bytes());
        out.push(0);
    }
    out
}

/// A dependency element with the nine fields.
fn dep(name: &str, req: &str) -> String {
    format!(
        "{{\"name\":\"{name}\",\"req\":\"{req}\",\"features\":[],\"optional\":false,\"default_features\":true,\"target\":null,\"kind\":\"normal\"}}"
    )
}

/// The path of a crate's entry below `.cache/`.
fn path_of(name: &str) -> String {
    lockmerge_cargo::index::entry_path(name).unwrap()
}

/// The fixture with its three lockfiles, its index files and its manifests
/// open to change.
struct Merge {
    case: Case,
    base: Lk,
    ours: Lk,
    theirs: Lk,
    index: BTreeMap<String, Vec<u8>>,
    /// The `[dependencies]` lines of `app`: base, ours, theirs, merged.
    deps: [Vec<&'static str>; 4],
}

const SHA2_DECL: &str = "sha2 = \"=0.11.1\"\n";
const MD5_DECL: &str = "md-5 = \"=0.11.0\"\n";

impl Merge {
    fn new() -> Merge {
        let case = fixture();
        let names = [
            "block-buffer",
            "cfg-if",
            "const-oid",
            "cpufeatures",
            "crypto-common",
            "digest",
            "hybrid-array",
            "libc",
            "md-5",
            "sha2",
            "typenum",
        ];
        let index = names
            .iter()
            .map(|n| {
                let path = path_of(n);
                (path.clone(), case.index.files(&path).remove(0))
            })
            .collect();
        Merge {
            base: Lk::read(&case.base),
            ours: Lk::read(&case.ours),
            theirs: Lk::read(&case.theirs),
            index,
            deps: [
                vec![],
                vec![SHA2_DECL],
                vec![MD5_DECL],
                vec![MD5_DECL, SHA2_DECL],
            ],
            case,
        }
    }

    /// Replaces `from` in the record of `version` of the file at `path`.
    fn record(&mut self, path: &str, version: &str, from: &str, to: &str) {
        let file = self.index.get_mut(&format!(".cache/{path}")).unwrap();
        let mut pieces: Vec<Vec<u8>> = file.split(|&b| b == 0).map(<[u8]>::to_vec).collect();
        let at = pieces.iter().position(|p| p == version.as_bytes()).unwrap() + 1;
        let json = String::from_utf8(pieces[at].clone()).unwrap();
        assert!(json.contains(from), "{from}: {json}");
        pieces[at] = json.replacen(from, to, 1).into_bytes();
        *file = pieces.join(&0);
    }

    /// Adds `element` to the dependencies of a record.
    fn lists(&mut self, path: &str, version: &str, element: &str) {
        self.record(
            path,
            version,
            "\"deps\":[",
            &format!("\"deps\":[{element},"),
        );
    }

    /// Adds a record to the index, in the crate's file if it has one.
    fn entry(&mut self, name: &str, version: &str, deps: &str) {
        let new = entry_file(name, version, deps);
        let file = self.index.entry(path_of(name)).or_default();
        if file.is_empty() {
            *file = new;
        } else {
            // Without the header: the five bytes and the index version string.
            file.extend_from_slice(&new[b"\x03\x02\0\0\0etag: x\0".len()..]);
        }
    }

    fn build(&self) -> (Case, FakeIndex) {
        let mut case = fixture();
        case.base = self.base.bytes();
        case.ours = self.ours.bytes();
        case.theirs = self.theirs.bytes();
        let manifest = |deps: &[&str]| {
            format!(
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\n{}",
                deps.concat()
            )
        };
        let root = "[workspace]\nmembers = [\"app\"]\nresolver = \"2\"\n";
        let mut m = FakeManifests::new()
            .with("Cargo.toml", ManifestResult::Merged(root.into()))
            .with(
                "app/Cargo.toml",
                ManifestResult::Merged(manifest(&self.deps[3]).into()),
            );
        for (i, role) in [Role::Base, Role::Ours, Role::Theirs]
            .into_iter()
            .enumerate()
        {
            m = m.with_side(role, "Cargo.toml", root.as_bytes()).with_side(
                role,
                "app/Cargo.toml",
                manifest(&self.deps[i]).as_bytes(),
            );
        }
        case.manifests = m;
        let mut index = FakeIndex::new();
        for (path, bytes) in &self.index {
            index = index.with(DIR, path, bytes);
        }
        (case, index)
    }
}

fn run(case: &Case, index: Option<&dyn IndexCache>, swapped: bool) -> Report {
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

/// The merged bytes, the same in both branch orders.
#[track_caller]
fn merged(m: &Merge) -> String {
    let (case, index) = m.build();
    let mut seen = Vec::new();
    for swapped in [false, true] {
        let report = run(&case, Some(&index), swapped);
        let Outcome::Clean(bytes) = report.outcome else {
            panic!("refused: {:?}", report.outcome);
        };
        assert!(report.applied.iter().any(|a| a.rule == "cargo.M5"));
        seen.push(String::from_utf8(bytes.into_bytes()).unwrap());
    }
    assert_eq!(seen[0], seen[1]);
    seen.remove(0)
}

/// The code and the `detail` of the refusal in each branch order.
#[track_caller]
fn refusals(case: &Case, index: Option<&dyn IndexCache>) -> [(String, String); 2] {
    [false, true].map(|swapped| {
        let report = run(case, index, swapped);
        let Outcome::Refused(r) = report.outcome else {
            panic!("merged: {:?}", report.applied);
        };
        let detail = r.facts.iter().find(|(k, _)| *k == "detail");
        (
            r.code.to_string(),
            detail.map_or(String::new(), |d| d.1.clone()),
        )
    })
}

/// Refused with R8, the detail containing `why`.
#[track_caller]
fn refused(m: &Merge, why: &str) {
    let (case, index) = m.build();
    for (code, detail) in refusals(&case, Some(&index)) {
        assert_eq!(code, "cargo.R8", "{detail}");
        assert!(detail.contains(why), "{why:?} not in {detail:?}");
    }
}

/// Refused, with whichever code.
#[track_caller]
fn refused_somehow(m: &Merge) -> String {
    let (case, index) = m.build();
    let [a, _] = refusals(&case, Some(&index));
    a.0
}

#[test]
fn the_higher_of_two_added_versions_is_kept() {
    let m = Merge::new();
    let expected = String::from_utf8(m.case.expected.clone().unwrap()).unwrap();
    assert!(!expected.contains("0.11.2"));
    assert_eq!(merged(&m), expected);
}

// Condition 1: releases of one source.

#[test]
fn a_prerelease_is_refused() {
    let mut m = Merge::new();
    let block = m.theirs.remove("digest", "0.11.2");
    m.theirs.insert(&block.replace("0.11.2", "0.11.2-rc.1"));
    m.record(
        DIGEST,
        "0.11.2",
        "\"vers\":\"0.11.2\"",
        "\"vers\":\"0.11.2-rc.1\"",
    );
    let file = m.index.get_mut(&path_of("digest")).unwrap();
    let mut pieces: Vec<&[u8]> = file.split(|&b| b == 0).collect();
    let at = pieces.iter().position(|p| *p == b"0.11.2").unwrap();
    pieces[at] = b"0.11.2-rc.1";
    *file = pieces.join(&0);
    refused(&m, "prerelease");
}

#[test]
fn versions_that_differ_only_in_build_metadata_are_refused() {
    let mut m = Merge::new();
    let block = m.theirs.remove("digest", "0.11.2");
    m.theirs.insert(&block.replace("0.11.2", "0.11.3+x"));
    m.record(
        DIGEST,
        "0.11.2",
        "\"vers\":\"0.11.2\"",
        "\"vers\":\"0.11.3+x\"",
    );
    let file = m.index.get_mut(&path_of("digest")).unwrap();
    let mut pieces: Vec<&[u8]> = file.split(|&b| b == 0).collect();
    let at = pieces.iter().position(|p| *p == b"0.11.2").unwrap();
    pieces[at] = b"0.11.3+x";
    *file = pieces.join(&0);
    refused(&m, "build metadata");
}

#[test]
fn a_branch_with_several_versions_in_the_class_is_refused() {
    let mut m = Merge::new();
    m.theirs.put("digest", "0.11.1", REG, &[]);
    m.theirs.edit("md-5", " \"digest\",", " \"digest 0.11.2\",");
    m.theirs.edit(
        "md-5",
        " \"digest 0.11.2\",",
        " \"digest 0.11.1\",\n \"digest 0.11.2\",",
    );
    m.entry("digest", "0.11.1", "");
    assert_eq!(refused_somehow(&m), "cargo.R8");
}
#[test]
fn a_version_that_base_holds_is_not_removed() {
    let mut m = Merge::new();
    let block = m.theirs.packages[&("digest".into(), "0.11.2".into())].clone();
    m.base.insert(&block);
    for name in [
        "block-buffer",
        "const-oid",
        "crypto-common",
        "hybrid-array",
        "typenum",
    ] {
        let (_, b) = m.theirs.packages.iter().find(|(k, _)| k.0 == name).unwrap();
        let b = b.clone();
        m.base.insert(&b);
    }
    let (case, index) = m.build();
    for swapped in [false, true] {
        let report = run(&case, Some(&index), swapped);
        assert!(matches!(report.outcome, Outcome::Refused(_)));
    }
}

/// Two sources are two crates: the rule does not point one at the other.
#[test]
fn a_git_crate_or_another_registry_is_not_the_same_crate() {
    for source in [GIT, "sparse+https://example.com/index/"] {
        let mut m = Merge::new();
        m.theirs.edit("digest", REG, source);
        let (case, index) = m.build();
        for swapped in [false, true] {
            let report = run(&case, Some(&index), swapped);
            assert!(
                !report.applied.iter().any(|a| a.rule == "cargo.M5"),
                "{source}"
            );
        }
    }
}

// Condition 2: the same resolved entry.

#[test]
fn different_dependencies_of_the_two_versions_are_refused() {
    let mut m = Merge::new();
    m.theirs.edit("digest", " \"const-oid\",\n", "");
    m.theirs.remove("const-oid", "0.10.3");
    refused(&m, "other dependencies");
}

/// The package between them differs too, so its own conflict refuses first.
/// Condition 2 has its own unit test.
#[test]
fn a_different_package_below_the_versions_is_refused() {
    let mut m = Merge::new();
    m.theirs.remove("typenum", "1.20.1");
    m.theirs.put("typenum", "1.19.0", REG, &[]);
    m.entry("typenum", "1.19.0", "");
    assert_eq!(refused_somehow(&m), "core.UNPROVEN");
}
// Condition 3: the same index description.

#[test]
fn a_difference_in_the_features_of_the_entries_is_refused() {
    for (from, to) in [
        ("\"alloc\":[]", "\"alloc\":[],\"unused\":[]"),
        ("\"dev\":[\"blobby\"]", "\"dev\":[]"),
        ("\"mac\":[\"dep:ctutils\"]", "\"mac\":[]"),
        ("\"features\":{", "\"links\":\"x\",\"features\":{"),
    ] {
        for version in ["0.11.2", "0.11.3"] {
            let mut m = Merge::new();
            m.record(DIGEST, version, from, to);
            refused(&m, "described differently");
        }
    }
}

#[test]
fn a_difference_in_any_field_of_a_dependency_is_refused() {
    // `zeroize`, optional and unused: its element ends the entry's `deps`.
    let from = "{\"name\":\"zeroize\",\"req\":\"^1.7\",\"features\":[],\"optional\":true,\"default_features\":false,\"target\":null,\"kind\":\"normal\"}";
    for (field, changed) in [
        ("\"name\":\"zeroize\"", "\"name\":\"other\""),
        ("\"req\":\"^1.7\"", "\"req\":\"^1.8\""),
        ("\"features\":[]", "\"features\":[\"x\"]"),
        ("\"optional\":true", "\"optional\":false"),
        ("\"default_features\":false", "\"default_features\":true"),
        ("\"target\":null", "\"target\":\"cfg(unix)\""),
        ("\"kind\":\"normal\"", "\"kind\":\"build\""),
        (
            "\"kind\":\"normal\"",
            "\"kind\":\"normal\",\"package\":\"p\"",
        ),
        (
            "\"kind\":\"normal\"",
            "\"kind\":\"normal\",\"registry\":\"r\"",
        ),
    ] {
        let mut m = Merge::new();
        m.record(DIGEST, "0.11.3", from, &from.replacen(field, changed, 1));
        refused(&m, "described differently");
    }
    // One more dependency, and the same one twice.
    for element in [dep("extra", "1"), from.to_string()] {
        let mut m = Merge::new();
        m.lists(DIGEST, "0.11.3", &element);
        refused(&m, "described differently");
    }
}

/// Development dependencies and the order of `deps` do not count.
#[test]
fn development_dependencies_may_differ() {
    let mut m = Merge::new();
    let dev = dep("extra", "1").replace("\"normal\"", "\"dev\"");
    m.lists(DIGEST, "0.11.3", &dev);
    merged(&m);
}

#[test]
fn an_entry_that_is_not_read_exactly_is_refused() {
    let unknown = dep("extra", "1").replace("\"kind\"", "\"artifact\":\"bin\",\"kind\"");
    for version in ["0.11.2", "0.11.3"] {
        let mut m = Merge::new();
        m.lists(DIGEST, version, &unknown);
        refused(&m, "not read");
    }
}

// Condition 4: every dependent of the lower version admits the higher one.

#[test]
fn a_dependent_whose_requirement_excludes_the_higher_version_is_refused() {
    for req in ["=0.11.2", "<0.11.3"] {
        let mut m = Merge::new();
        m.record(
            MD5,
            "0.11.0",
            "\"name\":\"digest\",\"req\":\"^0.11\",\"features\":[]",
            &format!("\"name\":\"digest\",\"req\":\"{req}\",\"features\":[]"),
        );
        refused(&m, "does not admit");
    }
}

/// Every listing counts, not just the first.
#[test]
fn one_listing_that_excludes_the_higher_version_is_refused() {
    let mut m = Merge::new();
    let second = dep("renamed", "=0.11.2").replace("\"kind\"", "\"package\":\"digest\",\"kind\"");
    m.lists(MD5, "0.11.0", &second);
    refused(&m, "does not admit");
}

#[test]
fn a_dependent_whose_entry_does_not_list_the_crate_is_refused() {
    let mut m = Merge::new();
    m.record(
        MD5,
        "0.11.0",
        "\"name\":\"digest\",\"req\":\"^0.11\",\"features\":[]",
        "\"name\":\"other\",\"req\":\"^0.11\",\"features\":[]",
    );
    refused(&m, "does not list");
}

/// A member that depends on the lower version itself was resolved without the
/// other branch's: M2 refuses first. Condition 4 has its own unit test.
#[test]
fn a_path_dependent_of_the_lower_version_is_refused() {
    let mut m = Merge::new();
    m.theirs
        .edit("app", " \"md-5\",", " \"digest\",\n \"md-5\",");
    m.deps[2] = vec!["digest = \"=0.11.2\"\n", MD5_DECL];
    m.deps[3] = vec!["digest = \"=0.11.2\"\n", MD5_DECL, SHA2_DECL];
    assert_eq!(refused_somehow(&m), "cargo.FEATURES");
}
/// A cold cache refuses, with R15 where V6's proof is the first to need it.
#[test]
fn a_missing_cache_or_entry_is_refused() {
    let (case, _) = Merge::new().build();
    for (code, _) in refusals(&case, None) {
        assert_eq!(code, "cargo.R15");
    }
    for name in ["digest", "md-5"] {
        let mut m = Merge::new();
        m.index.remove(&path_of(name));
        assert_eq!(refused_somehow(&m), "cargo.R15", "{name}");
    }
    // Another checksum on each version in turn.
    for (version, from) in [
        ("0.11.2", "\"cksum\":\"4850"),
        ("0.11.3", "\"cksum\":\"f1dd"),
    ] {
        let mut m = Merge::new();
        m.record(DIGEST, version, from, "\"cksum\":\"0000");
        assert_eq!(refused_somehow(&m), "cargo.R15", "{version}");
    }
}

// Condition 5: a dependent both branches hold.

/// Both branches also add `w`, which depends on `digest`, and `ryu`.
fn shared_dependent(theirs_w: &[&str]) -> Merge {
    let mut m = Merge::new();
    m.ours.put("w", "1.0.0", REG, &["digest", "typenum"]);
    m.theirs.put("w", "1.0.0", REG, theirs_w);
    m.entry(
        "w",
        "1.0.0",
        &[dep("digest", "^0.11"), dep("typenum", "1")].join(","),
    );
    for lock in [&mut m.ours, &mut m.theirs] {
        lock.edit("app", "\",\n]", "\",\n \"w\",\n]");
    }
    for deps in &mut m.deps[1..] {
        deps.push("w = \"1\"\n");
    }
    m
}

#[test]
fn a_dependent_both_branches_hold_is_pointed_at_the_higher_version() {
    let text = merged(&shared_dependent(&["digest", "typenum"]));
    assert!(text.contains("name = \"w\""));
    assert!(!text.contains("0.11.2"));
}

#[test]
fn a_dependent_that_differs_in_more_than_the_version_is_refused() {
    let m = shared_dependent(&["digest"]);
    assert_eq!(refused_somehow(&m), "core.UNPROVEN");
}

#[test]
fn index_directories_that_disagree_on_an_entry_are_refused() {
    let m = Merge::new();
    let (case, index) = m.build();
    let mut other = Merge::new();
    other.record(
        DIGEST,
        "0.11.3",
        "\"alloc\":[]",
        "\"alloc\":[],\"unused\":[]",
    );
    let path = path_of("digest");
    let index = index.with("other-1949cf8c6b5b557f", &path, &other.index[&path]);
    for (code, detail) in refusals(&case, Some(&index)) {
        assert_eq!(code, "cargo.R8");
        assert!(detail.contains("disagree"), "{detail}");
    }
}

/// Both branches also add `w`, which depends on `x`: ours at `ours`, theirs at
/// `theirs`. `digest` is higher on ours.
fn second_pair(ours: &str, theirs: &str) -> Merge {
    let mut m = Merge::new();
    for (lock, version) in [(&mut m.ours, ours), (&mut m.theirs, theirs)] {
        lock.put("w", "1.0.0", REG, &["x"]);
        lock.put("x", version, REG, &[]);
        lock.edit("app", "\",\n]", "\",\n \"w\",\n]");
    }
    m.entry("w", "1.0.0", &dep("x", "^1"));
    m.entry("x", "1.0.0", "");
    m.entry("x", "1.0.1", "");
    for deps in &mut m.deps[1..] {
        deps.push("w = \"1\"\n");
    }
    m
}

/// One branch's packages are kept whole, so the higher versions of several
/// crates must all be that branch's.
#[test]
fn higher_versions_from_both_branches_are_refused() {
    let text = merged(&second_pair("1.0.1", "1.0.0"));
    assert!(text.contains("name = \"x\"\nversion = \"1.0.1\""));
    assert!(!text.contains("name = \"x\"\nversion = \"1.0.0\""));
    // `w` then differs between the branches, which refuses before V4 does.
    assert_eq!(
        refused_somehow(&second_pair("1.0.0", "1.0.1")),
        "core.UNPROVEN"
    );
}

// Condition 6 and 7: nothing new is requested.

#[test]
fn a_feature_selection_of_the_lower_side_is_refused() {
    for decl in [
        "md-5 = { version = \"=0.11.0\", features = [\"oid\"] }\n",
        "md-5 = { version = \"=0.11.0\", default-features = false }\n",
    ] {
        let mut m = Merge::new();
        m.deps[2] = vec![decl];
        m.deps[3] = vec![decl, SHA2_DECL];
        assert_eq!(refused_somehow(&m), "cargo.R6");
    }
}
#[test]
fn an_added_package_with_other_features_than_its_counterpart_is_refused() {
    let mut m = Merge::new();
    m.record(MD5, "0.11.0", "\"oid\":[\"digest/oid\"]", "\"oid\":[]");
    refused(&m, "counterpart");
}

#[test]
fn an_added_package_that_lists_what_its_counterpart_does_not_is_refused() {
    let mut m = Merge::new();
    m.lists(MD5, "0.11.0", &dep("extra", "1"));
    refused(&m, "counterpart");
    // The same crate, listed with another requirement.
    let mut m = Merge::new();
    m.record(
        MD5,
        "0.11.0",
        "\"name\":\"cfg-if\",\"req\":\"^1\"",
        "\"name\":\"cfg-if\",\"req\":\"^1.0\"",
    );
    refused(&m, "counterpart");
}

/// Both entries list `libc` alike, but only the added package depends on it.
#[test]
fn an_added_package_with_an_edge_its_counterpart_lacks_is_refused() {
    let mut m = Merge::new();
    let libc = dep("libc", "0.2");
    m.lists(MD5, "0.11.0", &libc);
    m.lists(SHA2, "0.11.1", &libc);
    // Without the edge, the lists alone merge.
    merged(&m);
    let (_, block) = m.ours.packages.iter().find(|(k, _)| k.0 == "libc").unwrap();
    let block = block.clone();
    m.theirs.insert(&block);
    m.theirs
        .edit("md-5", " \"digest\",\n", " \"digest\",\n \"libc\",\n");
    refused(&m, "counterpart");
}

/// `sha2` is reached through `w` only, so nothing shows what its declaration
/// by `md-5`'s user would request.
#[test]
fn a_counterpart_that_no_path_package_declares_is_refused() {
    let mut m = Merge::new();
    m.ours.put("w", "1.0.0", REG, &["sha2"]);
    m.ours.edit("app", " \"sha2\",", " \"w\",");
    m.entry("w", "1.0.0", &dep("sha2", "0.11"));
    m.deps[1] = vec!["w = \"1\"\n"];
    m.deps[3] = vec![MD5_DECL, "w = \"1\"\n"];
    refused(&m, "counterpart");
}

/// `m` is added by theirs and requested by another package theirs adds.
#[test]
fn an_added_package_that_a_registry_package_requests_is_refused() {
    let mut m = Merge::new();
    m.theirs.put("w", "1.0.0", REG, &["md-5"]);
    m.theirs
        .edit("app", " \"md-5\",\n", " \"md-5\",\n \"w\",\n");
    m.entry("w", "1.0.0", &dep("md-5", "0.11"));
    m.deps[2].push("w = \"1\"\n");
    m.deps[3].push("w = \"1\"\n");
    refused(&m, "not only declared by a path package");
}

/// Base declares and locks `foo` 1.0.0; `version` is what `branch` moves it to
/// (1 ours, 2 theirs).
fn with_foo(branch: usize) -> Merge {
    let mut m = Merge::new();
    for (i, lock) in [&mut m.base, &mut m.ours, &mut m.theirs]
        .into_iter()
        .enumerate()
    {
        let version = if i == branch { "1.0.1" } else { "1.0.0" };
        lock.put("foo", version, REG, &[]);
        if i == 0 {
            lock.edit(
                "app",
                "\"0.1.0\"",
                "\"0.1.0\"\ndependencies = [\n \"foo\",\n]",
            );
        } else {
            lock.edit("app", "dependencies = [\n", "dependencies = [\n \"foo\",\n");
        }
    }
    for version in ["1.0.0", "1.0.1"] {
        m.entry("foo", version, "");
    }
    for deps in &mut m.deps {
        deps.insert(0, "foo = \"1\"\n");
    }
    m
}

#[test]
fn a_change_of_the_higher_side_to_a_package_of_its_own_is_kept() {
    let text = merged(&with_foo(1));
    assert!(text.contains("name = \"foo\"\nversion = \"1.0.1\""));
}

#[test]
fn a_change_of_the_lower_side_to_a_package_the_higher_side_holds_is_refused() {
    refused(&with_foo(2), "is not in the merged set as");
}
const DEV_FOO: &str = "[dev-dependencies]\nfoo = \"1\"\n";

/// `foo` is also a development dependency, on every branch.
fn with_dev_foo() -> Merge {
    let mut m = with_foo(0);
    for deps in &mut m.deps {
        deps.push(DEV_FOO);
    }
    m
}

/// Removing one of two declarations leaves the lockfile as it was.
#[test]
fn a_declaration_removed_by_the_lower_side_is_refused() {
    merged(&with_dev_foo());
    let mut m = with_dev_foo();
    m.deps[2].pop();
    m.deps[3].pop();
    refused(&m, "changes what");
}

/// The same removal by the higher side asks for nothing.
#[test]
fn a_declaration_removed_by_the_higher_side_is_kept() {
    let mut m = with_dev_foo();
    m.deps[1].pop();
    m.deps[3].pop();
    merged(&m);
}

/// A new declaration of a package the higher side holds, here with an edge and
/// without one.
#[test]
fn a_new_declaration_of_a_held_crate_by_the_lower_side_is_refused() {
    let mut m = Merge::new();
    m.theirs
        .edit("app", " \"md-5\",", " \"cfg-if\",\n \"md-5\",");
    m.deps[2].insert(0, "cfg-if = \"1\"\n");
    m.deps[3].insert(0, "cfg-if = \"1\"\n");
    refused(&m, "is not in the merged set as");

    let mut m = with_foo(0);
    m.deps[2].push(DEV_FOO);
    m.deps[3].push(DEV_FOO);
    refused(&m, "newly declares foo");
}

/// No manifest at all, and one whose text merge conflicts.
#[test]
fn missing_or_conflicting_manifests_are_refused() {
    let (mut case, index) = Merge::new().build();
    case.manifests = FakeManifests::new();
    for (code, _) in refusals(&case, Some(&index)) {
        assert_eq!(code, "cargo.R6");
    }
    let (mut case, index) = Merge::new().build();
    case.manifests = case
        .manifests
        .clone()
        .with("app/Cargo.toml", ManifestResult::Conflict);
    for (code, _) in refusals(&case, Some(&index)) {
        assert_eq!(code, "cargo.R6");
    }
}
