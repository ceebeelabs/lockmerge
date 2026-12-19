//! ADR 0037, a crate one branch adds to the workspace, through real `git merge`
//! and the built driver. The inputs are the corpus case
//! `tests/fixtures/cargo/nushell-nushell/7b2116dc290f` (its `case.toml` names
//! the repository and commits): theirs adds `crates/nu-plugin`. Each neighbor
//! is that case with one edit, and every merge runs in both branch orders.

use lockmerge_core::testkit::FakeIndex;
use lockmerge_core::{Context, Inputs, Outcome};
use lockmerge_env::{Git, GitManifests, Identified};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_lockmerge");
const PLUGIN: &str = "crates/nu-plugin/Cargo.toml";
const PROTOCOL: &str = "crates/nu-protocol/Cargo.toml";
const SIDES: [&str; 3] = ["base", "ours", "theirs"];

fn case_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/cargo/nushell-nushell/7b2116dc290f")
}

fn read_tree(root: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            read_tree(root, &path, out);
        } else {
            let rel = path.strip_prefix(root).unwrap().to_str().unwrap();
            out.insert(rel.to_string(), fs::read_to_string(&path).unwrap());
        }
    }
}

/// The files of base, ours and theirs, and the expected lockfile.
struct Merge {
    sides: BTreeMap<&'static str, BTreeMap<String, String>>,
    expected: String,
    /// Where git's directory-rename handling puts a file that a branch added,
    /// with `merge.directoryRenames` on.
    relocates: Option<&'static str>,
}

impl Merge {
    fn new() -> Merge {
        let case = case_dir();
        let sides = SIDES
            .into_iter()
            .map(|side| {
                let mut files = BTreeMap::new();
                let manifests = case.join("manifests").join(side);
                read_tree(&manifests, &manifests, &mut files);
                let lock = fs::read_to_string(case.join(side)).unwrap();
                files.insert("Cargo.lock".to_string(), lock);
                (side, files)
            })
            .collect();
        let expected = fs::read_to_string(case.join("expected")).unwrap();
        Merge {
            sides,
            expected,
            relocates: None,
        }
    }

    fn set(&mut self, side: &str, path: &str, text: &str) {
        let files = self.sides.get_mut(side).unwrap();
        files.insert(path.to_string(), text.to_string());
    }

    fn get(&self, side: &str, path: &str) -> String {
        self.sides[side][path].clone()
    }

    fn remove(&mut self, side: &str, path: &str) {
        assert!(self.sides.get_mut(side).unwrap().remove(path).is_some());
    }

    /// Replaces the one occurrence of `from` in each of `sides`.
    fn edit(&mut self, sides: &[&str], path: &str, from: &str, to: &str) {
        for side in sides {
            let text = self.get(side, path);
            assert_eq!(text.matches(from).count(), 1, "{side} {path}: {from:?}");
            self.set(side, path, &text.replace(from, to));
        }
    }

    fn append(&mut self, sides: &[&str], path: &str, more: &str) {
        for side in sides {
            let text = self.get(side, path);
            self.set(side, path, &format!("{text}{more}"));
        }
    }

    /// Theirs' new crate also depends on the held registry crate `name`, in its
    /// manifest and in the lockfiles.
    fn plugin_depends_on(&mut self, name: &str, requirement: &str) {
        self.edit(
            &["theirs"],
            PLUGIN,
            "[dependencies]\n",
            &format!("[dependencies]\n{name} = \"{requirement}\"\n"),
        );
        let mut names = ["capnp", "capnpc", "nu-protocol", name];
        let list =
            |names: &[&str]| -> String { names.iter().map(|n| format!(" \"{n}\",\n")).collect() };
        let from = &list(&names[..3]);
        names.sort();
        let to = &list(&names);
        self.edit(&["theirs"], "Cargo.lock", from, to);
        assert_eq!(self.expected.matches(from).count(), 1);
        self.expected = self.expected.replace(from, to);
    }

    /// The merged lockfile, or why the format refuses, with `first` as
    /// `HEAD`. The driver's own message leaves the detail out, so a refusal
    /// is asked for again from the format, over the same commits.
    fn run(&self, tag: &str, first: &str, second: &str) -> Result<String, String> {
        let repo = Repo::new(&format!("{tag}-{first}"));
        repo.git(&["init", "-q", "-b", "base"]);
        repo.commit_side(&self.sides["base"], "base");
        for side in ["ours", "theirs"] {
            repo.git(&["checkout", "-q", "-b", side, "base"]);
            repo.commit_side(&self.sides[side], side);
        }
        repo.git(&["checkout", "-q", first]);
        let install = repo.command(BIN).arg("install").output().unwrap();
        assert!(install.status.success());
        repo.write(".git/info/attributes", "Cargo.lock merge=lockmerge\n");
        if self.relocates.is_some() {
            repo.git(&["config", "merge.directoryRenames", "true"]);
        }
        let out = repo.output(&["merge", "--no-ff", "--no-commit", second]);
        if let Some(path) = self.relocates {
            let listed = repo.output(&["ls-files", "--", path]);
            assert!(!listed.stdout.is_empty(), "git did not place {path}");
        }
        let unmerged = repo.output(&["ls-files", "-u", "--", "Cargo.lock"]);
        if unmerged.stdout.is_empty() {
            Ok(fs::read_to_string(repo.work().join("Cargo.lock")).unwrap())
        } else {
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(stderr.contains("was not merged automatically"), "{stderr}");
            Err(self.why(&repo, first, second))
        }
    }

    fn why(&self, repo: &Repo, first: &str, second: &str) -> String {
        let commit = |rev: &str| {
            let out = repo.output(&["rev-parse", rev]);
            String::from_utf8(out.stdout).unwrap().trim().to_string()
        };
        let commits = Identified {
            base: commit("base"),
            ours: commit(first),
            theirs: commit(second),
        };
        let manifests = GitManifests::with_commits(Git::new().in_dir(repo.work()), commits);
        let index = FakeIndex::from_case_dir(&case_dir()).unwrap();
        let lock = |side: &str| self.sides[side]["Cargo.lock"].as_bytes();
        let inputs = Inputs {
            base: lock("base"),
            ours: lock(first),
            theirs: lock(second),
            path: "Cargo.lock",
        };
        let cx = Context::new(&manifests).with_index(&index);
        let report = lockmerge_cargo::format().merge(&inputs, &cx).unwrap();
        assert!(!matches!(report.outcome, Outcome::Clean(_)));
        format!("{:?}", report.outcome)
    }

    fn accepts(&self, tag: &str) {
        for (first, second) in [("ours", "theirs"), ("theirs", "ours")] {
            match self.run(tag, first, second) {
                Ok(lock) => assert_eq!(lock, self.expected, "{tag}, {first} first"),
                Err(why) => panic!("{tag}, {first} first: {why}"),
            }
        }
    }

    fn refuses(&self, tag: &str, because: &str) {
        for (first, second) in [("ours", "theirs"), ("theirs", "ours")] {
            match self.run(tag, first, second) {
                Ok(_) => panic!("{tag}, {first} first: merged"),
                Err(why) => assert!(why.contains(because), "{tag}, {first} first: {why}"),
            }
        }
    }
}

struct Repo {
    dir: PathBuf,
}

impl Repo {
    /// A repository with a `CARGO_HOME` that holds the case's index cache.
    fn new(tag: &str) -> Repo {
        let dir = std::env::temp_dir().join(format!("lockmerge-new-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("home")).unwrap();
        fs::create_dir_all(dir.join("repo")).unwrap();
        let index = case_dir().join("index");
        let mut files = BTreeMap::new();
        read_bytes(&index, &index, &mut files);
        for (rel, bytes) in files {
            let path = dir.join("cargo/registry/index").join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        Repo { dir }
    }

    fn work(&self) -> PathBuf {
        self.dir.join("repo")
    }

    fn command(&self, program: &str) -> Command {
        let bin_dir = Path::new(BIN).parent().unwrap();
        let path = format!(
            "{}:{}",
            bin_dir.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let mut c = Command::new(program);
        c.current_dir(self.work())
            .env("PATH", path)
            .env("HOME", self.dir.join("home"))
            .env("CARGO_HOME", self.dir.join("cargo"))
            .env("GIT_CONFIG_GLOBAL", self.dir.join("home/gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE");
        c
    }

    fn output(&self, args: &[&str]) -> Output {
        self.command("git").args(args).output().unwrap()
    }

    fn git(&self, args: &[&str]) {
        let out = self.output(args);
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn write(&self, rel: &str, text: &str) {
        let path = self.work().join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// Commits `files` as the whole tree.
    fn commit_side(&self, files: &BTreeMap<String, String>, message: &str) {
        for entry in fs::read_dir(self.work()).unwrap() {
            let path = entry.unwrap().path();
            if path.ends_with(".git") {
                continue;
            }
            if path.is_dir() {
                fs::remove_dir_all(path).unwrap();
            } else {
                fs::remove_file(path).unwrap();
            }
        }
        for (rel, text) in files {
            self.write(rel, text);
        }
        self.git(&["add", "-A", "-f"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", message]);
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn read_bytes(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            read_bytes(root, &path, out);
        } else {
            let rel = path.strip_prefix(root).unwrap().to_path_buf();
            out.insert(rel, fs::read(&path).unwrap());
        }
    }
}

#[test]
fn the_crate_one_branch_adds_is_accepted() {
    Merge::new().accepts("case");
}

#[test]
fn a_manifest_missing_on_one_side_but_present_in_base_is_refused() {
    let mut m = Merge::new();
    let plugin = m.get("theirs", PLUGIN);
    m.set("base", PLUGIN, &plugin);
    m.refuses("in-base", "crates/nu-plugin/Cargo.toml is missing on");
}

#[test]
fn a_deleted_or_renamed_manifest_is_refused() {
    let extra = "[package]\nname = \"extra\"\nversion = \"0.1.0\"\n";
    let with_extra = || {
        let mut m = Merge::new();
        for side in SIDES {
            m.set(side, "extra/Cargo.toml", extra);
        }
        m
    };
    with_extra().accepts("kept");
    for side in ["ours", "theirs"] {
        let mut deleted = with_extra();
        deleted.remove(side, "extra/Cargo.toml");
        let mut renamed = deleted;
        renamed.refuses(&format!("deleted-{side}"), "Cargo.toml is missing on");
        renamed.set(side, "moved/Cargo.toml", extra);
        renamed.refuses(&format!("renamed-{side}"), "Cargo.toml is missing on");
    }
}

#[test]
fn a_path_added_on_both_sides_is_refused() {
    let mut m = Merge::new();
    let plugin = m.get("theirs", PLUGIN);
    m.set("ours", PLUGIN, &plugin);
    m.refuses("both", "crates/nu-plugin/Cargo.toml is missing on");
}

#[test]
fn a_new_crate_that_selects_features_of_a_held_package_is_refused() {
    let protocol = "nu-protocol = { path = \"../nu-protocol\" }";
    let mut m = Merge::new();
    m.edit(
        &["theirs"],
        PLUGIN,
        protocol,
        "nu-protocol = { path = \"../nu-protocol\", default-features = false }",
    );
    m.refuses(
        "decl",
        "selects features of a package the other branch locks",
    );

    let mut m = Merge::new();
    m.append(
        &["theirs"],
        PLUGIN,
        "\n[features]\nx = [\"nu-protocol/y\"]\n",
    );
    m.refuses("feature", "names nu-protocol, which the other branch locks");

    // A feature that names only an unlocked dependency is the crate's own.
    let mut m = Merge::new();
    m.append(&["theirs"], PLUGIN, "\n[features]\nx = [\"capnp/y\"]\n");
    m.accepts("own-feature");
}

#[test]
fn a_held_registry_package_must_have_inert_default_features() {
    // serde 1.0.130: `default = ["std"]`, which is inert.
    let mut m = Merge::new();
    m.plugin_depends_on("serde", "1.0.130");
    m.accepts("serde");

    // chrono 0.4.19: its default features reach optional dependencies.
    let mut m = Merge::new();
    m.plugin_depends_on("chrono", "0.4.19");
    m.refuses("chrono", "are not inert");
}

#[test]
fn a_held_path_package_must_have_inert_default_features() {
    let mut m = Merge::new();
    m.append(
        &SIDES,
        PROTOCOL,
        "\n[features]\ndefault = [\"a\"]\na = []\n",
    );
    m.accepts("inert");

    let mut m = Merge::new();
    m.append(&SIDES, PROTOCOL, "\n[features]\ndefault = [\"serde/rc\"]\n");
    m.refuses("not-inert", "nu-protocol 0.1.0 are not inert");
}

#[test]
fn a_held_package_whose_entries_differ_is_refused() {
    let mut m = Merge::new();
    m.edit(
        &["ours"],
        PROTOCOL,
        "[dependencies]\n",
        "[dependencies]\ntitlecase = \"1.1.0\"\n",
    );
    m.edit(
        &["ours"],
        "Cargo.lock",
        " \"serde\",\n \"thiserror\",\n]\n\n[[package]]\nname = \"nu-table\"",
        " \"serde\",\n \"thiserror\",\n \"titlecase\",\n]\n\n[[package]]\nname = \"nu-table\"",
    );
    m.refuses(
        "differs",
        "nu-protocol 0.1.0 is not the same in both lockfiles",
    );
}

#[test]
fn a_new_glob_or_an_exclude_change_is_refused() {
    let mut m = Merge::new();
    let root = m.get("theirs", "Cargo.toml");
    let start = root.find("members = [").unwrap();
    let end = start + root[start..].find(']').unwrap() + 1;
    let globbed = format!("{}members = [\"crates/*\"]{}", &root[..start], &root[end..]);
    m.set("theirs", "Cargo.toml", &globbed);
    m.refuses("glob", "the new workspace glob");

    let mut m = Merge::new();
    m.edit(
        &["theirs"],
        "Cargo.toml",
        "members = [",
        "exclude = [\"other\"]\nmembers = [",
    );
    m.refuses("exclude", "`exclude`");
}

#[test]
fn a_declaration_of_the_new_crate_that_selects_is_refused() {
    let plain = "nu-plugin = { path = \"../nu-plugin\" }";
    let mut m = Merge::new();
    m.edit(
        &["theirs"],
        "crates/nu-command/Cargo.toml",
        plain,
        "nu-plugin = { path = \"../nu-plugin\", default-features = false }",
    );
    m.refuses("selects", "is new and selects");
}

#[test]
fn an_inherited_declaration_the_other_branch_changed_is_refused() {
    let inherits = || {
        let mut m = Merge::new();
        m.append(
            &SIDES,
            "Cargo.toml",
            "\n[workspace.dependencies]\ncapnp = \"0.14.3\"\n",
        );
        m.edit(
            &["theirs"],
            PLUGIN,
            "capnp = \"0.14.3\"",
            "capnp = { workspace = true }",
        );
        m
    };
    inherits().accepts("inherited");
    let mut m = inherits();
    m.edit(
        &["ours"],
        "Cargo.toml",
        "capnp = \"0.14.3\"",
        "capnp = \"0.15\"",
    );
    m.refuses("changed", "changes what it inherits");
}

#[test]
fn a_new_crate_whose_name_the_other_lockfile_has_is_refused() {
    let mut m = Merge::new();
    m.edit(
        &["ours"],
        "crates/nu-engine/Cargo.toml",
        "[dependencies]\n",
        "[dependencies]\nnu-plugin = \"0.9.0\"\n",
    );
    m.edit(
        &["ours"],
        "Cargo.lock",
        " \"itertools\",\n \"nu-parser\",\n \"nu-path\",\n \"nu-protocol\",\n]\n\n\
         [[package]]\nname = \"nu-json\"",
        " \"itertools\",\n \"nu-parser\",\n \"nu-path\",\n \"nu-plugin\",\n \"nu-protocol\",\n]\n\n\
         [[package]]\nname = \"nu-json\"",
    );
    let package = format!(
        "[[package]]\nname = \"nu-plugin\"\nversion = \"0.9.0\"\n\
         source = \"registry+https://github.com/rust-lang/crates.io-index\"\n\
         checksum = \"{}\"\n\n[[package]]\nname = \"nu-protocol\"",
        "0".repeat(64)
    );
    m.edit(
        &["ours"],
        "Cargo.lock",
        "[[package]]\nname = \"nu-protocol\"",
        &package,
    );
    m.refuses("name", "is also in base's or the other branch's lockfile");
}

/// Theirs' crate in `plugins/`, a directory base has. With ours moving that
/// directory away, git places the new manifest under the new name, where the
/// declarations that name `plugins/nu-plugin` do not find it.
#[test]
fn a_new_crate_in_a_directory_the_other_branch_renamed_is_refused() {
    const MOVED: &str = "plugins/nu-plugin/Cargo.toml";
    let in_plugins = || {
        let mut m = Merge::new();
        for side in SIDES {
            m.set(side, "plugins/README", "Plugins.\n");
        }
        m.edit(
            &["theirs"],
            "Cargo.toml",
            "\"crates/nu-plugin\"",
            "\"plugins/nu-plugin\"",
        );
        for path in [
            "crates/nu-command/Cargo.toml",
            "crates/nu-parser/Cargo.toml",
        ] {
            m.edit(
                &["theirs"],
                path,
                "\"../nu-plugin\"",
                "\"../../plugins/nu-plugin\"",
            );
        }
        m.edit(
            &["theirs"],
            PLUGIN,
            "\"../nu-protocol\"",
            "\"../../crates/nu-protocol\"",
        );
        let plugin = m.get("theirs", PLUGIN);
        m.remove("theirs", PLUGIN);
        m.set("theirs", MOVED, &plugin);
        // Git 2.50 looks for the directory's rename only when the adding
        // branch also puts a file directly in it.
        m.set("theirs", "plugins/NOTES", "Notes.\n");
        m
    };
    in_plugins().accepts("plugins");

    let mut m = in_plugins();
    m.remove("ours", "plugins/README");
    m.set("ours", "relocated/README", "Plugins.\n");
    m.relocates = Some("relocated/nu-plugin/Cargo.toml");
    m.refuses("dir-rename", "plugins/nu-plugin/Cargo.toml is missing on");
}
