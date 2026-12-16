//! Only operates on explicitly supplied files. No transport or device handles.
use super::{IndexFiles, candidates, directory};
use crate::{archive, read};
use anyhow::{Context, Result, ensure};
use clap::{Args, Subcommand};
use rigzen_core::{
    firmware::{self, Target},
    h90::install::{Playlist, Policy, Staged},
    source::{Installer, Source, resolve_collection},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Args)]
pub struct Input {
    source: PathBuf,
    /// Apply to every member of this collection index, including unused programs.
    #[arg(long,conflicts_with_all=["preset","h90_slot"])]
    collection: bool,
    /// Select one collection preset and both of its H90 roles.
    #[arg(long, conflicts_with = "h90_slot")]
    preset: Option<String>,
    /// Required only for an unpaired, standalone H90 program.
    #[arg(long)]
    h90_slot: Option<u8>,
    #[arg(long,default_value=firmware::COROS)]
    coros: String,
    #[arg(long,default_value=firmware::H90)]
    h90_firmware: String,
}

impl Input {
    fn open(&self) -> Result<Installer> {
        let target = Target {
            coros: self.coros.clone(),
            h90: self.h90_firmware.clone(),
        };
        if self.collection || self.preset.is_some() {
            let index = IndexFiles::open(&self.source)?;
            let member = |name: &str| index.member(name);
            if self.collection {
                return Installer::collection(&index.bytes, &target, member);
            }
            let source = resolve_collection(&index.bytes, self.preset.as_deref(), member)?
                .selected
                .context("missing preset")?;
            Installer::source(&source, &target, None)
        } else {
            Installer::source(
                &Source::parse(&read(&self.source)?)?,
                &target,
                self.h90_slot,
            )
        }
    }
}

#[derive(Args)]
pub struct Output {
    /// Create a new local folder and read every output back.
    #[arg(long, conflicts_with = "verify")]
    out: Option<PathBuf>,
    /// Rebuild in memory and compare an existing local folder, including its manifest.
    #[arg(long)]
    verify: Option<PathBuf>,
}

#[derive(Subcommand)]
pub enum Command {
    /// Compile, import, save and recall into an empty simulated H90 playlist.
    H90Rehearse {
        #[command(flatten)]
        input: Input,
        #[command(flatten)]
        output: Output,
    },
    /// Check all 99 saved files and identify structural INIT candidates in a playlist archive.
    #[command(name = "h90-inventory")]
    Inventory { playlist: PathBuf },
    /// Review offline create-only operations, stage local files or verify a staged set.
    H90Plan {
        #[command(flatten)]
        input: Input,
        /// Verified H90 playlist capture. Original read-only evidence.
        #[arg(long)]
        playlist: PathBuf,
        /// Explicit permitted new slots for offline staging. Other slots stay protected.
        #[arg(long, value_delimiter = ',')]
        allow_slot: Vec<u8>,
        /// Full native SHA-256 of the reviewed empty program.
        #[arg(long)]
        init_sha256: Option<String>,
        /// Create independently bound programs in a new private folder.
        #[arg(long, requires = "plan_id", conflicts_with = "verify")]
        stage: Option<PathBuf>,
        #[arg(long, requires = "stage")]
        plan_id: Option<String>,
        /// Verify an existing staging folder with the same baseline and policy.
        #[arg(long)]
        verify: Option<PathBuf>,
        /// Compare an independent saved playlist archive against verified staging.
        #[arg(long, conflicts_with = "stage")]
        after: Option<PathBuf>,
        /// Audit one previous import using its exact input, never as a source template.
        #[arg(long,requires="after",conflicts_with_all=["verify","stage"])]
        audit_import: Option<PathBuf>,
        /// Also check saved files and working controls in a subsequent playlist capture.
        #[arg(long, requires = "after")]
        recall: Vec<PathBuf>,
    },
}

fn playlist_capture(path: &Path) -> Result<Playlist> {
    archive::checked(path)?.installation_playlist()
}

fn native_name(slot: u8) -> String {
    format!("h90-{slot:02}-staged.pgm90")
}

fn write_stage(path: &Path, s: &Staged) -> Result<()> {
    let files = s
        .programs
        .iter()
        .map(|(&slot, b)| (native_name(slot), b.clone()))
        .collect::<BTreeMap<_, _>>();
    directory(
        path.to_owned(),
        true,
        files,
        Some(&serde_json::to_vec_pretty(&s.report)?),
    )
}

fn read_stage(path: &Path, plan: &Value) -> Result<Staged> {
    ensure!(
        path.symlink_metadata()?.is_dir(),
        "expected a staging directory"
    );
    let mut programs = BTreeMap::new();
    let mut files = BTreeMap::new();
    for (key, row) in plan["actions"]
        .as_object()
        .context("missing H90 plan actions")?
    {
        if row["action"] == "create_detached" {
            let slot = key.parse()?;
            let name = native_name(slot);
            let content = archive::member(path, &name)?;
            files.insert(name, content.clone());
            programs.insert(slot, content);
        }
    }
    let bytes = archive::member(path, "report.json")?;
    let report = serde_json::from_slice(&bytes)?;
    ensure!(
        serde_json::to_vec_pretty(&report)? == bytes,
        "noncanonical H90 staging report"
    );
    directory(path.to_owned(), false, files, Some(&bytes))?;
    Ok(Staged { programs, report })
}

impl Command {
    pub fn run(self) -> Result<()> {
        let result = match self {
            Self::H90Rehearse { input, output } => {
                let saved = input.open()?.rehearse_h90()?;
                candidates(
                    output.out.clone().or(output.verify),
                    output.out.is_some(),
                    saved.report,
                    saved.files,
                )?
            }
            Self::Inventory { playlist } => playlist_capture(&playlist)?.inventory()?,
            Self::H90Plan {
                input,
                playlist,
                allow_slot,
                init_sha256,
                stage,
                plan_id,
                verify,
                after,
                audit_import,
                recall,
            } => {
                let base = playlist_capture(&playlist)?;
                let policy = Policy {
                    allowed: allow_slot.iter().copied().collect(),
                    init_sha256,
                };
                ensure!(
                    policy.allowed.len() == allow_slot.len(),
                    "duplicate allowed slot"
                );
                let plan = input.open()?.h90_plan(&base, &policy)?;
                let after = after.as_deref().map(playlist_capture).transpose()?;
                let mut result = if let Some(candidate) = audit_import {
                    let saved = after.as_ref().context("missing post-import playlist")?;
                    plan.audit_import(&read(&candidate)?, saved)?
                } else if let Some(path) = stage.or(verify) {
                    if let Some(id) = plan_id {
                        let staged = plan.stage(&playlist_capture(&playlist)?, &id)?;
                        plan.verify_stage(&staged)?;
                        write_stage(&path, &staged)?;
                    }
                    let prepared = read_stage(&path, plan.report())?;
                    plan.verify_stage(&prepared)?;
                    if let Some(saved) = &after {
                        plan.compare_saved(&prepared, saved)?
                    } else {
                        json!({"staging":prepared.report,"file_readback_verified":true,"hardware_ready":false})
                    }
                } else {
                    ensure!(
                        after.is_none(),
                        "--after requires --verify or --audit-import"
                    );
                    plan.report().clone()
                };
                if !recall.is_empty() {
                    let saved = after.as_ref().context("missing post-import playlist")?;
                    let mut checks = BTreeMap::new();
                    for folder in recall {
                        let check = plan.compare_recall(saved, &playlist_capture(&folder)?)?;
                        let slot = check["slot"].as_u64().context("missing recalled slot")?;
                        ensure!(
                            checks.insert(slot, check).is_none(),
                            "duplicate H90 recall slot"
                        );
                    }
                    result["recall_observations"] = json!(checks);
                }
                result
            }
        };
        println!("{}", serde_json::to_string_pretty(&result)?);
        Ok(())
    }
}
