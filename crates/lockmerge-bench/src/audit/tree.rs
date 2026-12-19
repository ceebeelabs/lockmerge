//! Preparing the tree Cargo checks (ADR 0038): empty target stubs, or a
//! checkout of the original repository at the pinned commits.

use crate::util::{RunError, git_isolated, git_plain, run};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use toml_edit::{DocumentMut, Item, TableLike};

const GIT_TIMEOUT: Duration = Duration::from_secs(600);

/// `(repository-relative path, bytes)`.
pub type Files = Vec<(String, Vec<u8>)>;

/// `base` joined with `rel`, normalized. `None` if it leaves the tree.
fn join(base: &Path, rel: &str) -> Option<PathBuf> {
    let mut out = base.to_path_buf();
    for c in Path::new(rel).components() {
        match c {
            Component::Normal(n) => out.push(n),
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            _ => return None,
        }
    }
    Some(out)
}

/// The place of `rel` under `root`, refusing a path that leaves the tree,
/// also through a symlinked directory of a checkout.
fn place(root: &Path, rel: &Path) -> Result<PathBuf, String> {
    let unsafe_path = || format!("unsafe path `{}`", rel.display());
    if rel.as_os_str().is_empty() || !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(unsafe_path());
    }
    let mut dir = root.to_path_buf();
    for c in rel.parent().into_iter().flat_map(Path::components) {
        dir.push(c);
        if fs::symlink_metadata(&dir).is_ok_and(|m| m.is_symlink()) {
            return Err(unsafe_path());
        }
    }
    Ok(root.join(rel))
}

/// Writes a file, replacing what is there (a symlink too, never its target).
pub fn write(root: &Path, rel: &str, bytes: &[u8]) -> Result<(), String> {
    let path = place(root, Path::new(rel))?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{rel}: {e}"))?;
    }
    if fs::symlink_metadata(&path).is_ok() {
        fs::remove_file(&path).map_err(|e| format!("{rel}: {e}"))?;
    }
    fs::write(&path, bytes).map_err(|e| format!("{rel}: {e}"))
}

fn string<'a>(table: &'a dyn TableLike, key: &str) -> Option<&'a str> {
    table.get(key).and_then(Item::as_str)
}

/// The target files one manifest needs, relative to its package directory
/// (Cargo's target auto-discovery and the explicit target tables).
fn targets(manifest: &[u8]) -> Result<Vec<String>, String> {
    let doc: DocumentMut = std::str::from_utf8(manifest)
        .map_err(|e| e.to_string())?
        .parse()
        .map_err(|e: toml_edit::TomlError| e.to_string())?;
    let Some(package) = doc
        .get("package")
        .or_else(|| doc.get("project"))
        .and_then(Item::as_table_like)
    else {
        return Ok(Vec::new());
    };
    let name = string(package, "name").unwrap_or_default();
    let mut out = Vec::new();

    let lib = doc.get("lib").and_then(Item::as_table_like);
    let autolib = package.get("autolib").and_then(Item::as_bool) != Some(false);
    if let Some(lib) = lib {
        out.push(string(lib, "path").unwrap_or("src/lib.rs").to_string());
    } else if autolib {
        out.push("src/lib.rs".to_string());
    }

    let mut bins = 0;
    let default_run = string(package, "default-run");
    let mut default_declared = false;
    for (kind, dir) in [
        ("bin", "src/bin"),
        ("example", "examples"),
        ("test", "tests"),
        ("bench", "benches"),
    ] {
        let Some(item) = doc.get(kind) else { continue };
        let tables: Vec<&dyn TableLike> = match item {
            Item::ArrayOfTables(a) => a.iter().map(|t| t as &dyn TableLike).collect(),
            other => other
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_inline_table())
                .map(|t| t as &dyn TableLike)
                .collect(),
        };
        for t in tables {
            bins += usize::from(kind == "bin");
            let target = string(t, "name").unwrap_or_default();
            default_declared |= kind == "bin" && default_run == Some(target);
            out.push(match string(t, "path") {
                Some(p) => p.to_string(),
                None if kind == "bin" && target == name => "src/main.rs".to_string(),
                None => format!("{dir}/{target}.rs"),
            });
        }
    }
    // No library and no declared binary: the package needs a main.
    if lib.is_none() && !autolib && bins == 0 {
        out.push("src/main.rs".to_string());
    }
    // Cargo rejects a manifest whose `default-run` binary has no file.
    if let Some(run) = default_run.filter(|_| !default_declared) {
        out.push(if run == name {
            "src/main.rs".to_string()
        } else {
            format!("src/bin/{run}.rs")
        });
    }

    // `links` needs a build script, and so does a declared `build` path.
    match package.get("build") {
        Some(b) if b.as_str().is_some() => out.extend(b.as_str().map(str::to_string)),
        Some(b) if b.as_bool() == Some(false) => {}
        b => {
            if b.is_some() || package.contains_key("links") {
                out.push("build.rs".to_string());
            }
        }
    }
    Ok(out)
}

/// The lockfile, the manifests and an empty stub for every target of every
/// package among them. Returns the stubs written.
pub fn stub_tree(
    root: &Path,
    lockfile_path: &str,
    lock: &[u8],
    manifests: &Files,
) -> Result<Vec<String>, String> {
    write(root, lockfile_path, lock)?;
    for (rel, bytes) in manifests {
        write(root, rel, bytes)?;
    }
    let mut stubs = BTreeSet::new();
    for (rel, bytes) in manifests {
        let path = Path::new(rel);
        if path.file_name().is_none_or(|n| n != "Cargo.toml") {
            continue;
        }
        let dir = path.parent().unwrap_or(Path::new(""));
        for target in targets(bytes).map_err(|e| format!("{rel}: {e}"))? {
            let Some(stub) = join(dir, &target) else {
                return Err(format!("{rel}: target `{target}` leaves the tree"));
            };
            let at = place(root, &stub)?;
            if at.exists() {
                continue;
            }
            let stub = stub
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            write(root, &stub, b"")?;
            stubs.insert(stub);
        }
    }
    Ok(stubs.into_iter().collect())
}

fn git(mut cmd: Command, args: &[&str]) -> Result<Vec<u8>, String> {
    cmd.args(args);
    let what = format!("git {}", args.first().copied().unwrap_or_default());
    match run(cmd, GIT_TIMEOUT) {
        Ok(r) if r.ok() => Ok(r.stdout),
        Ok(r) => Err(format!("{what}: {}", r.stderr_text())),
        Err(RunError::Timeout) => Err(format!("{what}: timeout")),
        Err(RunError::Spawn(e)) => Err(format!("{what}: {e}")),
    }
}

/// A bare repository holding the pinned commits of one case.
pub struct Original {
    repo: PathBuf,
}

impl Original {
    /// Fetches the commits, without history, into `repo`.
    pub fn fetch(repo: PathBuf, url: &str, commits: &[&str]) -> Result<Original, String> {
        let is_sha = |s: &&str| s.len() >= 40 && s.bytes().all(|b| b.is_ascii_hexdigit());
        if url.is_empty() || url.starts_with('-') || !commits.iter().all(is_sha) {
            return Err("case.toml does not pin a repository and full commit ids".into());
        }
        fs::create_dir_all(&repo).map_err(|e| e.to_string())?;
        git(git_isolated(&repo), &["init", "-q", "--bare"])?;
        let mut args = vec!["fetch", "-q", "--depth", "1", "--no-tags", url];
        args.extend(commits);
        // The user's configuration: proxies and credentials.
        git(git_plain(&repo), &args)?;
        Ok(Original { repo })
    }

    fn files(&self, commit: &str) -> Result<BTreeSet<String>, String> {
        let out = git(
            git_isolated(&self.repo),
            &["ls-tree", "-r", "-z", "--name-only", commit],
        )?;
        Ok(out
            .split(|b| *b == 0)
            .filter(|p| !p.is_empty())
            .map(|p| String::from_utf8_lossy(p).into_owned())
            .collect())
    }

    fn checkout_paths(&self, root: &Path, commit: &str, paths: &[String]) -> Result<(), String> {
        let tree = format!("--work-tree={}", root.display());
        // In chunks, to stay under the command line limit.
        for chunk in paths.chunks(500) {
            let mut args = vec![
                "--literal-pathspecs",
                tree.as_str(),
                "checkout",
                "-q",
                "-f",
                commit,
                "--",
            ];
            args.extend(chunk.iter().map(String::as_str));
            git(git_isolated(&self.repo), &args)?;
        }
        Ok(())
    }

    /// Checks `commit` out into `root`, plus the files only `added` has over
    /// `base` (the other parent's new sources).
    pub fn checkout(
        &self,
        root: &Path,
        commit: &str,
        added: Option<(&str, &str)>,
    ) -> Result<(), String> {
        let have = self.files(commit)?;
        self.checkout_paths(root, commit, &[".".to_string()])?;
        if let Some((base, other)) = added {
            let base = self.files(base)?;
            let new: Vec<String> = self
                .files(other)?
                .into_iter()
                .filter(|p| !have.contains(p) && !base.contains(p))
                .collect();
            if !new.is_empty() {
                self.checkout_paths(root, other, &new)?;
            }
        }
        Ok(())
    }
}

/// Removes what would let the repository choose the programs Cargo runs: its
/// Cargo configuration and toolchain files. Cargo runs `rustc` for
/// `metadata`, and both of these can replace it.
fn remove_tool_configuration(dir: &Path) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let name = entry.file_name();
        let is_dir = entry.file_type().map_err(|e| e.to_string())?.is_dir();
        if name == ".cargo" {
            if is_dir {
                fs::remove_dir_all(&path).map_err(|e| e.to_string())?;
            } else {
                fs::remove_file(&path).map_err(|e| e.to_string())?;
            }
        } else if name == "rust-toolchain" || name == "rust-toolchain.toml" {
            fs::remove_file(&path).map_err(|e| e.to_string())?;
        } else if is_dir {
            remove_tool_configuration(&path)?;
        }
    }
    Ok(())
}

/// Writes the lockfile and manifests of the tree under test over a checkout.
/// A manifest of `known` that `manifests` lacks was removed by the merge.
pub fn overlay(
    root: &Path,
    lockfile_path: &str,
    lock: &[u8],
    manifests: &Files,
    known: &BTreeSet<&str>,
) -> Result<(), String> {
    remove_tool_configuration(root)?;
    let kept: BTreeSet<&str> = manifests.iter().map(|(rel, _)| rel.as_str()).collect();
    for rel in known.difference(&kept) {
        let path = place(root, Path::new(rel))?;
        if fs::symlink_metadata(&path).is_ok() {
            fs::remove_file(path).map_err(|e| format!("{rel}: {e}"))?;
        }
    }
    write(root, lockfile_path, lock)?;
    for (rel, bytes) in manifests {
        write(root, rel, bytes)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::TempDir;

    fn stubs(manifest: &str) -> Vec<String> {
        let tmp = TempDir::new("stubs").unwrap();
        let files = vec![("p/Cargo.toml".to_string(), manifest.as_bytes().to_vec())];
        stub_tree(tmp.path(), "Cargo.lock", b"", &files).unwrap()
    }

    #[test]
    fn a_plain_package_gets_a_library() {
        assert_eq!(stubs("[package]\nname = \"a\"\n"), ["p/src/lib.rs"]);
    }

    #[test]
    fn a_virtual_workspace_gets_nothing() {
        assert!(stubs("[workspace]\nmembers = []\n").is_empty());
    }

    #[test]
    fn declared_targets_and_build_scripts_get_their_files() {
        let got = stubs(
            "[package]\nname = \"a\"\nautolib = false\nlinks = \"z\"\n[[bin]]\nname = \"a\"\n\
             [[bin]]\nname = \"tool\"\n[[test]]\nname = \"t\"\npath = \"../shared/t.rs\"\n",
        );
        assert_eq!(
            got,
            [
                "p/build.rs",
                "p/src/bin/tool.rs",
                "p/src/main.rs",
                "shared/t.rs"
            ]
        );
        assert_eq!(
            stubs("[package]\nname = \"a\"\nbuild = false\nautolib = false\n"),
            ["p/src/main.rs"]
        );
    }

    #[test]
    fn default_run_gets_the_file_of_its_binary() {
        let package = "[package]\nname = \"a\"\ndefault-run = ";
        assert_eq!(
            stubs(&format!("{package}\"a\"\n")),
            ["p/src/lib.rs", "p/src/main.rs"]
        );
        assert_eq!(
            stubs(&format!("{package}\"tool\"\n")),
            ["p/src/bin/tool.rs", "p/src/lib.rs"]
        );
        // A declared binary of that name already says where its file is.
        assert_eq!(
            stubs(&format!(
                "{package}\"a\"\n[[bin]]\nname = \"a\"\npath = \"cli.rs\"\n"
            )),
            ["p/cli.rs", "p/src/lib.rs"]
        );
    }

    #[test]
    fn a_target_outside_the_tree_fails_the_preparation() {
        let tmp = TempDir::new("escape").unwrap();
        let files = vec![(
            "Cargo.toml".to_string(),
            b"[package]\nname = \"a\"\n[lib]\npath = \"../x.rs\"\n".to_vec(),
        )];
        assert!(stub_tree(tmp.path(), "Cargo.lock", b"", &files).is_err());
    }

    #[test]
    fn a_checkout_loses_its_tool_configuration() {
        let tmp = TempDir::new("config").unwrap();
        for rel in [".cargo/config.toml", "a/.cargo/config", "rust-toolchain"] {
            write(tmp.path(), rel, b"x").unwrap();
        }
        overlay(tmp.path(), "Cargo.lock", b"", &Vec::new(), &BTreeSet::new()).unwrap();
        assert!(!tmp.path().join(".cargo").exists());
        assert!(!tmp.path().join("a/.cargo").exists());
        assert!(!tmp.path().join("rust-toolchain").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_write_never_follows_a_symlink_out_of_the_tree() {
        let (tree, outside) = (TempDir::new("t").unwrap(), TempDir::new("o").unwrap());
        fs::write(outside.path().join("f"), b"keep").unwrap();
        std::os::unix::fs::symlink(outside.path(), tree.path().join("d")).unwrap();
        std::os::unix::fs::symlink(outside.path().join("f"), tree.path().join("f")).unwrap();
        assert!(write(tree.path(), "d/f", b"new").is_err());
        write(tree.path(), "f", b"new").unwrap();
        assert_eq!(fs::read(outside.path().join("f")).unwrap(), b"keep");
    }
}
