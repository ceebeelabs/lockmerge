//! Pure functions over the bytes of Cargo's registry index cache, for the
//! native-links proof (R15, V6), for a dependency a new version dropped (rule
//! F, ADRs 0024 and 0027) and for comparing two versions (rule M5, ADR 0026). The layout read here is pinned in
//! `docs/formats/cargo-registry-index.md`; anything not pinned there is
//! refused, never guessed. No I/O: `lockmerge-env` reads the files.

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// The directory of an index directory that holds the cached entry files.
pub const CACHE_DIR: &str = ".cache";

/// The cache version byte at the start of a cache file (Cargo 1.96.0).
const CACHE_VERSION: u8 = 3;
/// The highest index schema version recorded in the header (Cargo 1.96.0).
const INDEX_V_MAX: [u8; 4] = [2, 0, 0, 0];

/// The path of a crate's entry file in the cache of one index directory, from
/// the crate name: `.cache/` and then the index path by name length (`1/n`,
/// `2/nn`, `3/n/nnn`, `ab/cd/abcdef`). `None` for a name that is not made of
/// ASCII lowercase letters, digits, `-` and `_`, whose file name was not
/// verified.
pub fn entry_path(name: &str) -> Option<String> {
    let ok = !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
    if !ok {
        return None;
    }
    let rel = match name.len() {
        1 => format!("1/{name}"),
        2 => format!("2/{name}"),
        3 => format!("3/{}/{name}", &name[..1]),
        _ => format!("{}/{}/{name}", &name[..2], &name[2..4]),
    };
    Some(format!("{CACHE_DIR}/{rel}"))
}

/// Why a cache file is not read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryError(pub String);

fn bad<T>(why: &str) -> Result<T, EntryError> {
    Err(EntryError(why.to_string()))
}

/// One record of a cache file: the version text and the JSON of that version,
/// not yet parsed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record<'a> {
    pub version: &'a str,
    pub json: &'a str,
}

/// Splits a cache file into its records, if it has exactly the layout of the
/// format document: the header, the index version string and NUL-ended pairs.
pub fn parse_entry(bytes: &[u8]) -> Result<Vec<Record<'_>>, EntryError> {
    let Some((&version, rest)) = bytes.split_first() else {
        return bad("the file is empty");
    };
    if version != CACHE_VERSION {
        return bad("the cache version is not 3");
    }
    let Some(rest) = rest.strip_prefix(&INDEX_V_MAX) else {
        return bad("the highest index version is not 2");
    };
    // After the header: the index version string, then pairs, each piece ended
    // by a NUL, and nothing after the last NUL.
    let Some(body) = rest.strip_suffix(&[0]) else {
        return bad("the file does not end with a NUL");
    };
    let pieces: Vec<&[u8]> = body.split(|&b| b == 0).collect();
    // The index version string, then a version text and a JSON per record.
    if pieces.len().is_multiple_of(2) {
        return bad("a record has no JSON");
    }
    let mut records = Vec::new();
    for pair in pieces[1..].chunks(2) {
        let (Ok(version), Ok(json)) = (std::str::from_utf8(pair[0]), std::str::from_utf8(pair[1]))
        else {
            return bad("a record is not UTF-8");
        };
        records.push(Record { version, json });
    }
    Ok(records)
}

/// The fields of one version the proof reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexVersion {
    pub name: String,
    pub vers: String,
    pub cksum: String,
    pub links: Option<String>,
}

impl Record<'_> {
    /// Parses the record's JSON. Exact: the fields of the format document, no
    /// others assumed, and a `links` that is anything but absent, `null` or a
    /// non-empty string is refused.
    pub fn summary(&self) -> Result<IndexVersion, EntryError> {
        let Ok(Value::Object(o)) = serde_json::from_str::<Value>(self.json) else {
            return bad("the JSON is not an object");
        };
        let string = |key: &str| match o.get(key) {
            Some(Value::String(s)) => Ok(s.clone()),
            _ => bad(&format!("`{key}` is not a string")),
        };
        let vers = string("vers")?;
        if vers != self.version {
            return bad("`vers` differs from the version text in front of it");
        }
        match o.get("v") {
            None => {}
            Some(Value::Number(n)) if n.as_u64().is_some_and(|n| n == 1 || n == 2) => {}
            _ => return bad("`v` is not 1 or 2"),
        }
        let links = match o.get("links") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
            _ => return bad("`links` is not a non-empty string"),
        };
        Ok(IndexVersion {
            name: string("name")?,
            vers,
            cksum: string("cksum")?,
            links,
        })
    }

    /// Every name that the record's dependencies other than development
    /// dependencies go by: the `name` of each and, for a renamed one, its
    /// `package`. Normal and build dependencies, optional and target-specific
    /// ones included. A `deps` that is not read exactly, development
    /// dependencies included, is refused as a whole.
    pub fn dependency_names(&self) -> Result<BTreeSet<String>, EntryError> {
        let Ok(Value::Object(o)) = serde_json::from_str::<Value>(self.json) else {
            return bad("the JSON is not an object");
        };
        let Some(Value::Array(deps)) = o.get("deps") else {
            return bad("`deps` is not an array");
        };
        let mut names = BTreeSet::new();
        for dep in deps {
            let Value::Object(d) = dep else {
                return bad("a dependency is not an object");
            };
            let name = match d.get("name") {
                Some(Value::String(s)) if !s.is_empty() => s,
                _ => return bad("the `name` of a dependency is not a non-empty string"),
            };
            let package = match d.get("package") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) if !s.is_empty() => Some(s),
                _ => return bad("the `package` of a dependency is not a non-empty string"),
            };
            let development = match d.get("kind") {
                None | Some(Value::Null) => false,
                Some(Value::String(s)) if s == "normal" || s == "build" => false,
                Some(Value::String(s)) if s == "dev" => true,
                _ => return bad("the `kind` of a dependency is not `normal`, `build` or `dev`"),
            };
            // Cargo does not propagate the development dependencies of a
            // dependency, so one cannot produce an edge.
            if !development {
                names.extend([Some(name), package].into_iter().flatten().cloned());
            }
        }
        Ok(names)
    }
}

/// The keys of a dependency element that rule M5 compares.
const DEPENDENCY_KEYS: [&str; 9] = [
    "name",
    "package",
    "req",
    "features",
    "default_features",
    "optional",
    "target",
    "kind",
    "registry",
];

/// One dependency other than a development dependency, with every field the
/// format document lists.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Dependency {
    pub name: String,
    pub package: Option<String>,
    pub req: String,
    pub features: Vec<String>,
    pub default_features: bool,
    pub optional: bool,
    pub target: Option<String>,
    /// A build dependency; otherwise a normal one.
    pub build: bool,
    pub registry: Option<String>,
}

impl Dependency {
    /// Whether this is a dependency on the crate `name`.
    pub fn is_on(&self, name: &str) -> bool {
        folded(self.package.as_deref().unwrap_or(&self.name)) == folded(name)
    }
}

/// What an index entry says about a version besides its identity (rule M5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Description {
    pub links: Option<String>,
    pub features: BTreeMap<String, Vec<String>>,
    pub features2: BTreeMap<String, Vec<String>>,
    /// Sorted, repeats kept; development dependencies are left out.
    pub dependencies: Vec<Dependency>,
}

fn strings(v: &Value) -> Option<Vec<String>> {
    v.as_array()?
        .iter()
        .map(|i| i.as_str().map(str::to_string))
        .collect()
}

fn feature_table(v: &Value) -> Option<BTreeMap<String, Vec<String>>> {
    v.as_object()?
        .iter()
        .map(|(k, v)| Some((k.clone(), strings(v)?)))
        .collect()
}

/// One element of `deps`; `None` for a development dependency.
fn dependency(d: &Value) -> Result<Option<Dependency>, EntryError> {
    let Value::Object(d) = d else {
        return bad("a dependency is not an object");
    };
    let optional_text = |key: &str| match d.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if !s.is_empty() => Ok(Some(s.clone())),
        _ => bad(&format!(
            "the `{key}` of a dependency is not a non-empty string"
        )),
    };
    let text = |key: &str| match optional_text(key)? {
        Some(s) => Ok(s),
        None => bad(&format!("a dependency has no `{key}`")),
    };
    let flag = |key: &str| match d.get(key) {
        Some(Value::Bool(b)) => Ok(*b),
        _ => bad(&format!("the `{key}` of a dependency is not a boolean")),
    };
    let name = text("name")?;
    let package = optional_text("package")?;
    let build = match d.get("kind") {
        None | Some(Value::Null) => false,
        Some(Value::String(s)) if s == "normal" => false,
        Some(Value::String(s)) if s == "build" => true,
        Some(Value::String(s)) if s == "dev" => return Ok(None),
        _ => return bad("the `kind` of a dependency is not `normal`, `build` or `dev`"),
    };
    if let Some(key) = d.keys().find(|k| !DEPENDENCY_KEYS.contains(&k.as_str())) {
        return bad(&format!("a dependency has the key `{key}`"));
    }
    let Some(features) = d.get("features").and_then(strings) else {
        return bad("the `features` of a dependency is not an array of strings");
    };
    Ok(Some(Dependency {
        name,
        package,
        req: text("req")?,
        features,
        default_features: flag("default_features")?,
        optional: flag("optional")?,
        target: optional_text("target")?,
        build,
        registry: optional_text("registry")?,
    }))
}

impl Record<'_> {
    /// The description rule M5 compares, read as the format document says.
    pub fn description(&self) -> Result<Description, EntryError> {
        let links = self.summary()?.links;
        let Ok(Value::Object(o)) = serde_json::from_str::<Value>(self.json) else {
            return bad("the JSON is not an object");
        };
        let Some(features) = o.get("features").and_then(feature_table) else {
            return bad("`features` is not an object of string arrays");
        };
        let features2 = match o.get("features2") {
            None => BTreeMap::new(),
            Some(v) => match feature_table(v) {
                Some(t) => t,
                None => return bad("`features2` is not an object of string arrays"),
            },
        };
        let Some(Value::Array(deps)) = o.get("deps") else {
            return bad("`deps` is not an array");
        };
        let mut dependencies = Vec::new();
        for d in deps {
            dependencies.extend(dependency(d)?);
        }
        dependencies.sort();
        Ok(Description {
            links,
            features,
            features2,
            dependencies,
        })
    }
}

/// The one description of `name` `version` that every matching record has, or
/// why there is none.
pub fn describe(
    files: &[Vec<u8>],
    name: &str,
    version: &str,
    cksum: &str,
) -> Result<Description, String> {
    let mut found: Option<Description> = None;
    for (record, _) in matching(files, name, version, cksum) {
        let d = record
            .description()
            .map_err(|e| format!("the index entry is not read: {}", e.0))?;
        if found.as_ref().is_some_and(|f| *f != d) {
            return Err("index directories disagree on the entry".into());
        }
        found = Some(d);
    }
    found.ok_or_else(|| NO_ENTRY.into())
}

/// What the cache says about one registry package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IndexLookup {
    /// An entry matches name, version and `cksum`; its `links`, if any.
    Found { links: Option<String> },
    /// Nothing proves it; the reason.
    Unavailable(String),
}

/// Looks `name` `version` up in the entry files of every index directory
/// (`files`, one per directory that has one). A file that is not read exactly
/// contributes nothing. The lookup is `Found` only if some file has exactly one
/// record of that version whose name, `vers` and `cksum` equal the arguments,
/// and every matching record of every file has the same `links`.
pub fn lookup(files: &[Vec<u8>], name: &str, version: &str, cksum: &str) -> IndexLookup {
    let found: Vec<Option<String>> = matching(files, name, version, cksum)
        .into_iter()
        .map(|(_, v)| v.links)
        .collect();
    match found.split_first() {
        None => IndexLookup::Unavailable(NO_ENTRY.into()),
        Some((first, rest)) if rest.iter().all(|l| l == first) => IndexLookup::Found {
            links: first.clone(),
        },
        Some(_) => IndexLookup::Unavailable("index directories disagree on `links`".into()),
    }
}

const NO_ENTRY: &str = "no index entry matches name, version and checksum";

/// The matching record of each file that has one: the file is read exactly,
/// exactly one of its records has that version, and that record's `name`,
/// `vers` and `cksum` equal the arguments.
fn matching<'a>(
    files: &'a [Vec<u8>],
    name: &str,
    version: &str,
    cksum: &str,
) -> Vec<(Record<'a>, IndexVersion)> {
    let one = |bytes: &'a Vec<u8>| {
        let mut same = parse_entry(bytes).ok()?;
        same.retain(|r| r.version == version);
        if same.len() != 1 {
            return None;
        }
        let record = same.remove(0);
        let v = record.summary().ok()?;
        (v.name == name && v.vers == version && v.cksum == cksum).then_some((record, v))
    };
    files.iter().filter_map(one).collect()
}

/// A crate name with the differences crates.io does not tell apart removed
/// (letter case, and `-` against `_`).
pub(crate) fn folded(name: &str) -> String {
    name.to_ascii_lowercase().replace('_', "-")
}

/// Proves that the index entry of `name` `version`, a registry package, lists
/// none of the crates in `dropped` as a dependency that could produce an edge
/// (ADRs 0024 and 0027), or says why that is not proven. An
/// entry must match as for [`lookup`], every matching record's dependencies
/// must be read exactly, and none may go by a dropped name. Names are compared
/// folded, which can only refuse more.
pub fn never_lists(
    files: &[Vec<u8>],
    name: &str,
    version: &str,
    cksum: &str,
    dropped: &BTreeSet<&str>,
) -> Result<(), String> {
    let found = matching(files, name, version, cksum);
    if found.is_empty() {
        return Err(NO_ENTRY.into());
    }
    for (record, _) in found {
        let listed: BTreeSet<String> = record
            .dependency_names()
            .map_err(|e| format!("the index entry is not read: {}", e.0))?
            .iter()
            .map(|n| folded(n))
            .collect();
        if let Some(d) = dropped.iter().find(|d| listed.contains(&folded(d))) {
            return Err(format!("the index entry still lists the dependency {d}"));
        }
    }
    Ok(())
}
