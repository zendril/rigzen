//! Only startup arguments can name files. Saved inventories are outputs, never proof.
use crate::{h90_live, qc_catalog, read, write_new};
use anyhow::{Context, Result, ensure};
use clap::Args;
use rigzen_core::{
    inventory::{Builder, Inventory, Query},
    qc::Catalog,
};
use serde::Deserialize;
use std::path::{Path, PathBuf};

mod assistant;
mod native;

#[derive(Args)]
pub(crate) struct Inputs {
    /// Private JSON file containing QC inputs and/or H90 selections. Relative paths use its folder.
    #[arg(long)]
    manifest: Option<PathBuf>,
    /// Check every sound in a private deployment layout in isolated simulated storage.
    #[arg(long)]
    deployment: Option<PathBuf>,
    /// Private QC catalog. Use a manifest instead to include H90 sessions.
    #[arg(long, conflicts_with = "manifest")]
    catalog: Option<PathBuf>,
    #[arg(long, requires = "catalog")]
    library: Option<PathBuf>,
    #[arg(long, requires = "catalog")]
    evidence: Vec<PathBuf>,
    /// New private full inventory (.json). Never overwritten.
    #[arg(long, conflicts_with = "mcp")]
    out: Option<PathBuf>,
    /// New private stand-alone, searchable report.
    #[arg(long, conflicts_with = "mcp")]
    html: Option<PathBuf>,
    /// Share a fixed offline inventory over stdio.
    #[arg(long)]
    mcp: bool,
    #[command(flatten)]
    filter: Filter,
}

#[derive(Args, Deserialize, rmcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Filter {
    /// One of the kinds in the summary.
    #[arg(long)]
    kind: Option<String>,
    /// Find an ID, model, key or reason.
    #[arg(long)]
    search: Option<String>,
    /// Choose a stage listed in the current inventory summary.
    #[arg(long)]
    stage: Option<String>,
    /// Limit the selected stage to a single state.
    #[arg(long, requires = "stage")]
    state: Option<String>,
    /// Start of the next 40-row page.
    #[arg(long)]
    offset: Option<usize>,
}

impl Filter {
    fn query(&self, report: &Inventory) -> Result<serde_json::Value> {
        report.query(self.options())
    }

    pub(crate) fn requested(&self) -> bool {
        self.kind.is_some()
            || self.search.is_some()
            || self.stage.is_some()
            || self.state.is_some()
            || self.offset.is_some()
    }

    pub(crate) fn options(&self) -> Query<'_> {
        Query {
            kind: self.kind.as_deref(),
            search: self.search.as_deref(),
            stage: self.stage.as_deref(),
            state: self.state.as_deref(),
            offset: self.offset.unwrap_or(0),
        }
    }
}

use rmcp::schemars;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    qc: Option<Quad>,
    h90: Option<Eventide>,
    #[serde(default)]
    native_scenes: Vec<native::Trial>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Quad {
    catalog: PathBuf,
    library: Option<PathBuf>,
    #[serde(default)]
    evidence: Vec<PathBuf>,
    #[serde(default)]
    saves: Vec<QuadSave>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct QuadSave {
    session: PathBuf,
    #[serde(default)]
    variation: bool,
    reopen: Option<String>,
    catalog: Option<PathBuf>,
    library: Option<PathBuf>,
    // None uses the primary trials. An explicit list restores the original
    // control scope, including an empty scope, without changing primary rows.
    evidence: Option<Vec<PathBuf>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Eventide {
    library: PathBuf,
    // Optional fresh same-unit reference set for authoring rows only.
    authoring_library: Option<PathBuf>,
    examples: Vec<Example>,
    #[serde(default)]
    saves: Vec<h90_live::RecordedSave>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Example {
    source: PathBuf,
    selection: PathBuf,
    #[serde(default)]
    exercises: Vec<PathBuf>,
    #[serde(default)]
    additional: Vec<ExerciseHistory>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExerciseHistory {
    selection: PathBuf,
    exercises: Vec<PathBuf>,
}

impl Quad {
    fn scope(
        root: &Path,
        catalog: &Path,
        library: Option<&Path>,
        evidence: &[PathBuf],
    ) -> Result<Catalog> {
        let mut book = Catalog::load(&read(&root.join(catalog))?)?;
        if let Some(library) = library {
            book = book.with_library(&read(&root.join(library))?)?;
        }
        let proof = evidence.iter().map(|dir| root.join(dir)).collect();
        qc_catalog::with_evidence(book, proof)
    }

    fn load(self, root: &Path) -> Result<(Builder, Catalog)> {
        ensure!(self.saves.len() <= 99, "too many saved QC examples");
        let book = Self::scope(root, &self.catalog, self.library.as_deref(), &self.evidence)?;
        let mut builder = Builder::new(Some(&book))?;
        for (i, save) in self.saves.into_iter().enumerate() {
            let original;
            let scope =
                if save.catalog.is_some() || save.library.is_some() || save.evidence.is_some() {
                    original = Self::scope(
                        root,
                        save.catalog.as_deref().unwrap_or(&self.catalog),
                        save.library.as_deref().or(self.library.as_deref()),
                        save.evidence.as_deref().unwrap_or(&self.evidence),
                    )
                    .with_context(|| format!("invalid QC input scope at save {}", i + 1))?;
                    &original
                } else {
                    &book
                };
            let path = root.join(save.session);
            let replay = if save.variation {
                crate::tone::variation_save(&path, scope)
            } else {
                crate::tone::original_save(&path, scope)
            };
            replay
                .and_then(|tone| {
                    let tone = match save.reopen {
                        Some(name) => crate::tone::with_reopen(tone, &path, &name, scope)?,
                        None => tone,
                    };
                    if save.variation {
                        builder.add_qc_variation(&tone)
                    } else {
                        builder.add_qc_save(&tone)
                    }
                })
                .with_context(|| format!("invalid saved QC example {}", i + 1))?;
        }
        Ok((builder, book))
    }
}

impl Manifest {
    fn load(self, root: &Path, layout: Option<&Path>) -> Result<Inventory> {
        let (mut builder, catalog) = match self.qc {
            Some(q) => {
                let (builder, book) = q.load(root)?;
                (builder, Some(book))
            }
            None => (Builder::new(None)?, None),
        };
        if let Some(path) = layout {
            let bytes = crate::private_files::read(path)?;
            let layout = path.canonicalize()?;
            let review = rigzen_core::sound::recovery::Review {
                catalog: catalog.as_ref(),
                ..Default::default()
            };
            builder.add_deployment(&bytes, &review, |file| {
                crate::profiles::deployment_member(&layout, file)
            })?;
        }
        if let Some(h90) = self.h90 {
            ensure!(
                (1..=99).contains(&h90.examples.len()),
                "use 1 to 99 H90 selections"
            );
            let library = root.join(h90.library);
            for (i, e) in h90.examples.into_iter().enumerate() {
                let source = read(&root.join(e.source))?;
                let history: Vec<_> = e.exercises.into_iter().map(|p| root.join(p)).collect();
                let (session, lib) =
                    h90_live::open(&source, &library, &root.join(e.selection), &history)
                        .with_context(|| {
                            format!("invalid H90 selection or exercise at example {}", i + 1)
                        })?;
                ensure!(
                    e.additional.len() <= 32,
                    "too many additional H90 histories"
                );
                let mut other = Vec::new();
                for (j, prior) in e.additional.into_iter().enumerate() {
                    ensure!(
                        !prior.exercises.is_empty(),
                        "missing additional H90 exercise"
                    );
                    let sequence: Vec<_> =
                        prior.exercises.into_iter().map(|p| root.join(p)).collect();
                    let (trial, _) =
                        h90_live::open(&source, &library, &root.join(prior.selection), &sequence)
                            .with_context(|| {
                            format!("invalid H90 history {} for example {}", j + 1, i + 1)
                        })?;
                    other.push(trial);
                }
                if i == 0
                    && let Some(ref dir) = h90.authoring_library
                {
                    let current = crate::h90_factory::load(&root.join(dir), lib.profile())?;
                    builder.authoring_library(&session, &lib, &current)?;
                }
                builder
                    .add_h90_with_history(&session, &lib, &other)
                    .with_context(|| format!("invalid H90 inventory example {}", i + 1))?;
            }
            ensure!(h90.saves.len() <= 99, "too many saved H90 examples");
            for (i, save) in h90.saves.into_iter().enumerate() {
                save.replay(root, &library, &mut builder)
                    .with_context(|| format!("invalid saved H90 example {}", i + 1))?;
            }
        }
        ensure!(
            self.native_scenes.len() <= 99,
            "too many native scene trials"
        );
        for (index, trial) in self.native_scenes.into_iter().enumerate() {
            trial
                .replay(root, &mut builder)
                .with_context(|| format!("invalid native scene trial {}", index + 1))?;
        }
        builder.finish()
    }
}

pub(crate) fn from_manifest(path: &Path) -> Result<Inventory> {
    load_manifest(path, None)
}

fn load_manifest(path: &Path, layout: Option<&Path>) -> Result<Inventory> {
    let m: Manifest =
        serde_json::from_value(rigzen_core::device_profile::strict_json(&read(path)?)?)?;
    ensure!(
        m.qc.is_some() || m.h90.is_some() || !m.native_scenes.is_empty(),
        "empty inventory manifest"
    );
    m.load(path.parent().context("missing manifest folder")?, layout)
}

impl Inputs {
    pub(crate) fn run(self) -> Result<()> {
        let f = self.filter;
        let query = f.requested();
        ensure!(
            !query || (!self.mcp && self.out.is_none() && self.html.is_none()),
            "use filters only for a CLI query"
        );
        let report = if let Some(path) = self.manifest {
            load_manifest(&path, self.deployment.as_deref())?
        } else {
            let qc = self.catalog.map(|catalog| Quad {
                catalog,
                library: self.library,
                evidence: self.evidence,
                saves: Vec::new(),
            });
            Manifest {
                qc,
                h90: None,
                native_scenes: vec![],
            }
            .load(Path::new(""), self.deployment.as_deref())?
        };
        if self.mcp {
            return assistant::serve(report);
        }
        if let Some(path) = self.out {
            write_new(&path, &serde_json::to_vec(&report)?)?;
        }
        if let Some(path) = self.html {
            write_new(&path, html(&report)?.as_bytes())?;
        }
        let value = if query {
            f.query(&report)?
        } else {
            report.summary().clone()
        };
        println!("{}", serde_json::to_string_pretty(&value)?);
        Ok(())
    }
}

fn html(report: &Inventory) -> Result<String> {
    let data = serde_json::to_string(report)?.replace('<', "\\u003c");
    Ok(include_str!("inventory/report.html").replacen("__RIGZEN_DATA__", &data, 1))
}
