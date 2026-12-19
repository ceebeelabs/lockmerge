//! The Cargo.lock format of lockmerge (`docs/formats/cargo-lock.md`, ADR 0008
//! and ADR 0014).
//!
//! - [`parse`] reads a lockfile with `toml_edit` read-only and refuses every
//!   form it does not handle (R1, R9 to R11, `CANON`).
//! - [`model`] keys packages by (name, version, source) and resolves every
//!   dependency edge to a full id per input file.
//! - [`write`] is the canonical writer for versions 3 and 4. No TOML library
//!   writes output (the `display` feature of `toml_edit` is off).
//! - [`CargoFormat`] applies the base rules of the engine to resolved
//!   packages, refuses what they cannot settle, validates the merged set (V2
//!   to V5) and writes it.
//!
//! - The manifest rules (M1 to M3, B1, C, D, F) read `Cargo.toml` through
//!   [`lockmerge_core::Manifests`] ([`manifest`], [`find`]) and refuse with R14
//!   when a manifest is unavailable or not read exactly.
//! - A change of dependency targets that one branch made to a registry package,
//!   and that the index entries show no feature selection can affect, is taken
//!   (ADR 0029).
//! - Two compatible versions that the branches add, one each, are one when the
//!   index cache, the lockfiles and the manifests prove the higher serves both
//!   and nothing new is requested (M5, ADR 0026); otherwise V4 refuses (R8).
//! - A crate one branch added to the workspace is read from that branch's
//!   manifest when it cannot interact with the other branch (ADR 0037);
//!   otherwise the manifest rules refuse (R14).
//! - [`union`] reads a manifest text conflict that is two insertions in one
//!   dependency table as both (M4, ADR 0019); every other conflict is R14.
//! - A source change one branch made to a git or registry package is a
//!   one-sided move (R12, ADR 0023), proven like a version
//!   change and refused with R12 when its own conditions fail.
//! - The native-links proof (V6, refused as R15) reads Cargo's registry index
//!   cache through [`lockmerge_core::IndexCache`] ([`index`], pinned in
//!   `docs/formats/cargo-registry-index.md`) when each side added different
//!   packages, and the `links` of path packages from their merged manifests
//!   (ADR 0034). A git package among the added ones, an absent cache, an entry
//!   or manifest not read exactly, or a repeated value is refused with R15.
//! - Rule F reads the same cache when a one-sided or M1 bump of a registry
//!   crate drops a dependency, and accepts it only if the entry of the new or
//!   higher version lists it at most as a development dependency (ADRs 0024
//!   and 0027); otherwise it refuses with `FEATURES`, or in M1 with R3.
//! - A new plain declaration of a crate the other branch locked with another
//!   entry passes the feature comparisons only if the merged set meets the
//!   conditions of ADR 0025 (`inert.rs`); otherwise it refuses with `FEATURES`.
//!
//! [`Format::diagnose`] lists every refusal a case would get instead of the
//! first, for the benchmark only; it never produces a merged lockfile.
//!
//! Unchanged inputs are returned byte for byte by the engine (`core.S1`)
//! before any parsing.

#![forbid(unsafe_code)]

mod added;
mod codes;
pub mod find;
mod higher;
pub mod index;
mod inert;
pub mod manifest;
mod merge;
pub mod model;
mod moves;
pub mod parse;
mod requests;
mod retarget;
mod rules;
mod shared;
mod sources;
mod union;
pub mod write;

pub use codes::{CARGO, CODES, RULES};
pub use model::{Id, Lock, Package};
/// The version requirement test of the manifest rules, for the benchmark's
/// diagnosis.
pub use shared::admits;

use lockmerge_core::{
    CodeDef, Conflict, Context, Diagnosis, Draft, EnvelopeDiagnosis, Error, Findings, Format,
    FormatId, Inputs, Pipeline, Proof, Refusal, Removal, Report, Role, RuleDef, Sealed, Verdict,
    engine,
};
use shared::Shared;
use std::cell::OnceCell;
use std::collections::BTreeMap;

/// The Cargo.lock format. Register it with the CLI through [`format`].
#[derive(Clone, Copy, Debug, Default)]
pub struct CargoFormat;

/// The format as the CLI and the benchmark see it.
pub fn format() -> &'static dyn Format {
    static CARGO_FORMAT: CargoFormat = CargoFormat;
    &CARGO_FORMAT
}

impl Format for CargoFormat {
    fn id(&self) -> FormatId {
        CARGO
    }

    fn matches(&self, file_name: &str) -> bool {
        file_name == "Cargo.lock"
    }

    fn rules(&self) -> &'static [RuleDef] {
        RULES
    }

    fn codes(&self) -> &'static [CodeDef] {
        CODES
    }

    fn merge(&self, inputs: &Inputs<'_>, cx: &Context<'_>) -> Result<Report, Error> {
        engine::run(&Run::new(inputs.path), inputs, cx)
    }

    fn diagnose(&self, inputs: &Inputs<'_>, cx: &Context<'_>) -> Result<Diagnosis, Error> {
        engine::diagnose(&Run::new(inputs.path), inputs, cx)
    }
}

/// One merge run. The manifest rules need the three parsed lockfiles in the
/// per-key and prune steps, which the engine hands to the format only in the
/// envelope step, so the run keeps them from there on.
struct Run {
    path: String,
    shared: OnceCell<Shared>,
}

impl Run {
    fn new(path: &str) -> Self {
        Self {
            path: path.to_string(),
            shared: OnceCell::new(),
        }
    }

    fn shared(&self) -> &Shared {
        self.shared
            .get()
            .expect("the engine runs the envelope before any other step")
    }
}

impl Pipeline for Run {
    type Model = Lock;
    type Key = Id;
    type Unit = Package;

    fn id(&self) -> FormatId {
        CARGO
    }

    fn rules(&self) -> &'static [RuleDef] {
        RULES
    }

    fn codes(&self) -> &'static [CodeDef] {
        CODES
    }

    fn matches(&self, file_name: &str) -> bool {
        file_name == "Cargo.lock"
    }

    fn parse(&self, role: Role, bytes: &[u8]) -> Result<Lock, Refusal> {
        parse::parse(role, bytes)
    }

    fn envelope(&self, models: [&Lock; 3], cx: &Context<'_>) -> Result<Vec<Proof>, Refusal> {
        let sh = self.shared.get_or_init(|| Shared::new(models, &self.path));
        rules::envelope(models, sh, cx)
    }

    fn diagnose_envelope(&self, models: [&Lock; 3], cx: &Context<'_>) -> EnvelopeDiagnosis {
        let sh = self.shared.get_or_init(|| Shared::new(models, &self.path));
        rules::diagnose(models, sh, cx)
    }

    fn units(&self, model: &Lock) -> BTreeMap<Id, Package> {
        // M5: every edge into a version it drops is one into the version kept.
        let sh = self.shared();
        model
            .packages
            .iter()
            .map(|(id, p)| {
                let package = Package {
                    checksum: p.checksum.clone(),
                    edges: sh.repointed(&p.edges),
                };
                (id.clone(), package)
            })
            .collect()
    }

    fn decide(&self, conflict: &Conflict<'_, Id, Package>, cx: &Context<'_>) -> Verdict<Package> {
        merge::decide(self.shared(), cx, conflict)
    }

    fn prune(&self, draft: &Draft<Id, Package>, cx: &Context<'_>) -> Vec<Removal<Id>> {
        merge::prune(self.shared(), draft, cx)
    }

    fn validate(&self, draft: &Draft<Id, Package>, cx: &Context<'_>) -> Findings {
        rules::validate(draft, self.shared(), cx)
    }

    fn serialize(&self, sealed: &Sealed<Id, Package>, models: [&Lock; 3]) -> Vec<u8> {
        let items: Vec<(&Id, &Package)> = sealed.iter().collect();
        // The envelope guarantees the three versions agree, and `validate`
        // (V5) that the set can be written; a panic here is caught by the
        // driver and leaves the file untouched (ADR 0013).
        write::render(models[0].version, &items)
            .expect("V5 checked that the merged set can be written")
    }
}
