//! Only operates on explicitly supplied files. No transport or device handles.
use super::{IndexFiles, candidates, directory};
use crate::{archive, read};
use anyhow::{Context, Result, ensure};
use clap::{Args, Subcommand};
use rigzen_core::{
    firmware::{self, Target},
    h90::install::{DeviceProfile, Playlist, Policy, Staged},
    source::{InstalledPrograms, Installer},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Args, Clone)]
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
    pub(crate) fn paired(source: PathBuf, preset: String) -> Self {
        Self {
            collection: false,
            preset: Some(preset),
            ..Self::whole(source)
        }
    }

    pub(crate) fn whole(source: PathBuf) -> Self {
        Self {
            source,
            collection: true,
            preset: None,
            h90_slot: None,
            coros: firmware::COROS.into(),
            h90_firmware: firmware::H90.into(),
        }
    }

    pub(crate) fn open(&self) -> Result<Installer> {
        let target = Target {
            coros: self.coros.clone(),
            h90: self.h90_firmware.clone(),
        };
        if self.collection {
            let index = IndexFiles::open(&self.source)?;
            Installer::collection(&index.bytes, &target, |name| index.member(name))
        } else {
            super::Selection {
                source: self.source.clone(),
                preset: self.preset.clone(),
                manual: false,
            }
            .open()?
            .installer(&target, self.h90_slot)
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
    /// Report source coverage, creation blockers and possible pre-existing copies offline.
    Readiness {
        #[command(flatten)]
        input: Input,
        /// Optional QC working capture. Include a target archive to check model layouts.
        #[arg(long)]
        capture: Option<PathBuf>,
        /// Optional subsequent clean QC vacant-position capture for checking starting defaults.
        #[arg(long, requires = "capture")]
        blank: Option<PathBuf>,
        /// Optional checked H90 archive for all saved playlist entries.
        #[arg(long)]
        playlist: Option<PathBuf>,
    },
    /// Make a separate paired trial collection with new names and logical slots.
    Trial {
        source: PathBuf,
        /// Select one paired preset from a complete collection index.
        #[arg(long)]
        preset: Option<String>,
        #[arg(long)]
        qc_name: String,
        #[arg(long)]
        on_load_slot: u8,
        #[arg(long)]
        on_load_name: String,
        #[arg(long, requires = "manual_name")]
        manual_slot: Option<u8>,
        #[arg(long, requires = "manual_slot")]
        manual_name: Option<String>,
        #[command(flatten)]
        output: Output,
    },
    /// Rehearse only supported sparse changes on a separate working grid. Show remaining gaps.
    QcCheckpoint {
        #[command(flatten)]
        input: Input,
        /// QC working grid, with no device or destination assumptions.
        #[arg(long, conflicts_with = "capture", required_unless_present = "capture")]
        qc: Option<PathBuf>,
        /// Checked working or vacant-position QC archive.
        #[arg(long)]
        capture: Option<PathBuf>,
    },
    /// Compare two QC model catalogs and show the impact on the declared sources.
    QcCatalogDiff {
        #[command(flatten)]
        input: Input,
        /// Earlier QC target folder or unbound model-repo.bin.
        #[arg(long)]
        before: PathBuf,
        /// Later QC target folder or unbound model-repo.bin.
        #[arg(long)]
        after: PathBuf,
        /// Fail if catalog continuity or the supported source layouts cannot be established.
        #[arg(long)]
        require_stable: bool,
    },
    /// Inspect a QC readback, separating provenance drift from other settings.
    QcMigration {
        #[command(flatten)]
        input: Input,
        /// A native QC preset projection or export.
        #[arg(long, conflicts_with = "capture", required_unless_present = "capture")]
        qc: Option<PathBuf>,
        /// A verified QC working-grid capture.
        #[arg(long)]
        capture: Option<PathBuf>,
    },
    /// Trace a named QC preset across ordered archives, separating tags, settings and directory changes.
    QcHistory {
        #[command(flatten)]
        input: Input,
        /// Zero-based monitored position, selected in the first and last captures.
        #[arg(long)]
        position: u8,
        /// Repeat for each working capture, oldest first. Intermediate positions can differ.
        #[arg(long, required = true)]
        capture: Vec<PathBuf>,
    },
    /// Audit a previous QC creation or copy from four archives without issuing a plan.
    QcAudit {
        #[command(flatten)]
        input: Input,
        #[arg(long)]
        before: PathBuf,
        #[arg(long)]
        after: PathBuf,
        #[arg(long)]
        away: PathBuf,
        #[arg(long)]
        recalled: PathBuf,
        /// Zero-based destination position.
        #[arg(long)]
        position: u8,
        /// Historical display name if different from the source.
        #[arg(long)]
        name: Option<String>,
    },
    /// Bind offline QC staging to two matching archives and a checked empty position.
    QcPlan(Box<QcReview>),

    /// Rehearse one new QC preset and all its H90 roles on copies of target inventories.
    PairedPlan {
        #[command(flatten)]
        input: Input,
        /// Earlier QC working capture with all directory record digests.
        #[arg(long)]
        before: PathBuf,
        /// Later matching QC capture.
        #[arg(long)]
        check: PathBuf,
        /// Explicit zero-based destination position.
        #[arg(long)]
        position: u8,
        /// H90 target capture including identity, effects and all saved programs.
        #[arg(long)]
        playlist: PathBuf,
        /// Comma-separated permitted simulated H90 slots. Must cover both roles if present.
        #[arg(long, value_delimiter = ',')]
        allow_slot: Vec<u8>,
        /// INIT SHA-256 shared by both slots, or two slot=SHA entries in ascending order separated by a comma.
        #[arg(long)]
        init_sha256: Option<String>,
        /// Provide this plan's ID to run the simulation on both inventories.
        #[arg(long)]
        simulate: Option<String>,
    },

    /// Install into empty simulated devices, recall all sounds and check both pairing modes.
    Rehearse {
        #[command(flatten)]
        input: Input,
        /// Optional zero-based simulated QC position for a single preset.
        #[arg(long)]
        qc_position: Option<u8>,
        #[command(flatten)]
        output: Output,
    },
    /// Compile, import, save and recall into an empty simulated H90 playlist.
    H90Rehearse {
        #[command(flatten)]
        input: Input,
        #[command(flatten)]
        output: Output,
    },
    /// Audit one historical import frame against its exact historical input. Never replay it.
    H90AuditRequest {
        #[arg(long)]
        playlist: PathBuf,
        #[arg(long)]
        slot: u8,
        #[arg(long)]
        request: PathBuf,
        #[arg(long)]
        program: PathBuf,
    },
    /// Check archived identity and effects replies with optional playlist cross-checks.
    H90Target {
        #[arg(long)]
        identity: PathBuf,
        #[arg(long)]
        effects: PathBuf,
        #[arg(long)]
        playlist: Option<PathBuf>,
    },
    /// Check all 99 saved files and identify structural INIT candidates in a playlist archive.
    #[command(name = "h90-inventory")]
    Inventory { playlist: PathBuf },
    /// Check existing H90 dependencies for each preset and list missing working observations.
    H90References {
        #[command(flatten)]
        input: Input,
        /// Full target archive. Its active selection is observation zero.
        #[arg(long)]
        playlist: PathBuf,
        /// Another active program on the same complete saved playlist. Repeat once per slot.
        #[arg(long, value_name = "ARCHIVE")]
        working: Vec<PathBuf>,
    },
    /// Review offline create-only operations, stage local files or verify a staged set.
    H90Plan(Box<H90Review>),
}

#[derive(Args)]
pub struct H90Review {
    #[command(flatten)]
    input: Input,
    /// Verified H90 playlist capture. Original read-only evidence.
    #[arg(long)]
    playlist: PathBuf,
    /// Explicit permitted new slots for offline staging. Other slots stay protected.
    #[arg(long, value_delimiter = ',')]
    allow_slot: Vec<u8>,
    /// Reviewed INIT SHA-256, or two slot=SHA entries in ascending order separated by a comma.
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
    /// Rehearse exactly one staged import in memory against a matching playlist.
    #[arg(long,requires_all=["verify","stage_id"],conflicts_with="after")]
    simulate_import: Option<PathBuf>,
    /// Reviewed staging identifier for a single in-memory import.
    #[arg(long, requires = "simulate_import")]
    stage_id: Option<String>,
    /// Check a single archived H90 slot-change response against the saved playlist.
    #[arg(long, requires = "after")]
    response: Option<PathBuf>,
    /// Compare an independent saved playlist archive against verified staging.
    #[arg(long, conflicts_with = "stage")]
    after: Option<PathBuf>,
    /// Audit one previous import using its exact input, never as a source template.
    #[arg(long,requires="after",conflicts_with_all=["verify","stage"])]
    audit_import: Option<PathBuf>,
    /// Also check saved files and working controls in a subsequent playlist capture.
    #[arg(long, requires = "after")]
    recall: Vec<PathBuf>,
}

impl H90Review {
    fn review(self) -> Result<Value> {
        let Self {
            input,
            playlist,
            allow_slot,
            init_sha256,
            stage,
            plan_id,
            verify,
            simulate_import,
            stage_id,
            response,
            after,
            audit_import,
            recall,
        } = self;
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
            let binding = plan.stage_id(&prepared)?;
            if let Some(check) = simulate_import {
                plan.simulate_import(
                    &prepared,
                    &playlist_capture(&check)?,
                    stage_id.as_deref().context("missing stage ID")?,
                )?
            } else if let Some(saved) = &after {
                plan.compare_saved(&prepared, saved)?
            } else {
                json!({"staging":prepared.report,"stage_id":binding,"file_readback_verified":true,"hardware_ready":false})
            }
        } else {
            ensure!(
                after.is_none(),
                "--after requires --verify or --audit-import"
            );
            plan.report().clone()
        };
        if let Some(response) = response {
            let saved = after.as_ref().context("missing post-import playlist")?;
            result["response"] = plan.check_response(&read(&response)?, saved)?;
        }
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
        Ok(result)
    }
}

pub(crate) fn playlist_capture(path: &Path) -> Result<Playlist> {
    archive::checked(path)?.installation_playlist()
}

fn native_name(slot: u8) -> String {
    format!("h90-{slot:02}-staged.pgm90")
}

pub(crate) fn write_stage(path: &Path, s: &Staged) -> Result<()> {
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

pub(crate) fn read_stage(path: &Path, plan: &Value) -> Result<Staged> {
    let mut slots = Vec::new();
    for (key, row) in plan["actions"]
        .as_object()
        .context("missing H90 plan actions")?
    {
        if row["action"] == "create_detached" {
            slots.push(key.parse()?);
        }
    }
    read_slots(path, &slots)
}

pub(crate) fn read_slots(path: &Path, slots: &[u8]) -> Result<Staged> {
    ensure!(
        path.symlink_metadata()?.is_dir(),
        "expected a staging directory"
    );
    let mut programs = BTreeMap::new();
    let mut files = BTreeMap::new();
    for &slot in slots {
        let name = native_name(slot);
        let content = archive::member(path, &name)?;
        files.insert(name, content.clone());
        programs.insert(slot, content);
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

#[derive(Args)]
pub struct QcReview {
    #[command(flatten)]
    inputs: QcInputs,
    /// Check a later working capture at this still-vacant directory position.
    #[arg(long)]
    vacant: Option<PathBuf>,
    /// Compare the actual unsaved buffer with the plan, without simulating any fixes.
    #[arg(long,requires_all=["vacant","plan_id"],conflicts_with_all=["stage","verify","after"])]
    inspect_working: Option<PathBuf>,
    /// Exact review identifier. Required for local staging and recall checks.
    #[arg(long)]
    plan_id: Option<String>,
    #[arg(long,requires="plan_id",conflicts_with_all=["verify","after"])]
    stage: Option<PathBuf>,
    #[arg(long, requires = "plan_id", conflicts_with = "after")]
    verify: Option<PathBuf>,
    /// Compare post-create, away and back working captures.
    #[arg(long,requires_all=["plan_id","away","recalled"])]
    after: Option<PathBuf>,
    #[arg(long, requires = "after")]
    away: Option<PathBuf>,
    #[arg(long, requires = "after")]
    recalled: Option<PathBuf>,
}

#[derive(Args)]
pub(crate) struct QcInputs {
    #[command(flatten)]
    pub(crate) input: Input,
    /// First complete, clean QC archive with private record bindings.
    #[arg(long)]
    pub(crate) before: PathBuf,
    /// A second, later clean observation of the same grid and selection.
    #[arg(long)]
    pub(crate) check: PathBuf,
    /// Explicit zero-based setlist position.
    #[arg(long)]
    pub(crate) position: u8,
    /// Explicit new display name for the destination only.
    #[arg(long)]
    pub(crate) name: Option<String>,
    /// Final H90 target archive after all programs were saved. No imports.
    #[arg(long, requires = "load_working")]
    pub(crate) installed_playlist: Option<PathBuf>,
    /// Reference existing programs with fully explained numeric spelling or line endings.
    /// Cannot be used as verification of a new import.
    #[arg(long, requires = "installed_playlist")]
    pub(crate) existing_h90: bool,
    /// Separate target observation with the preset-load program active.
    #[arg(long, requires = "installed_playlist")]
    pub(crate) load_working: Option<PathBuf>,
    /// Target observation of the manual program, if declared.
    #[arg(long, requires = "installed_playlist")]
    pub(crate) manual_working: Option<PathBuf>,
}

impl QcInputs {
    pub(crate) fn selection(&self) -> Result<rigzen_core::capture::SelectionPlan> {
        archive::checked(&self.before)?.qc()?.plan_selection(
            archive::checked(&self.check)?.qc()?,
            self.position,
            None,
        )
    }
    pub(crate) fn installed(&self) -> Result<Playlist> {
        playlist_capture(
            self.installed_playlist
                .as_deref()
                .context("missing installed H90 playlist")?,
        )
    }

    pub(crate) fn plan(&self) -> Result<rigzen_core::source::QcPlan> {
        self.plan_from(&self.input.open()?)
    }

    pub(crate) fn plan_from(&self, installer: &Installer) -> Result<rigzen_core::source::QcPlan> {
        let parse = |p: &Path| archive::checked(p)?.qc();
        let saved = self
            .installed_playlist
            .as_deref()
            .map(playlist_capture)
            .transpose()?;
        let load = self
            .load_working
            .as_deref()
            .map(playlist_capture)
            .transpose()?;
        let manual = self
            .manual_working
            .as_deref()
            .map(playlist_capture)
            .transpose()?;
        let programs = match (saved.as_ref(), load.as_ref(), manual.as_ref()) {
            (None, None, None) => None,
            (Some(saved), Some(on_load), manual) => Some(InstalledPrograms {
                saved,
                on_load,
                manual,
            }),
            _ => {
                anyhow::bail!("provide the final H90 playlist and a working capture for each role")
            }
        };
        if self.existing_h90 {
            return installer.qc_plan_with_references(
                parse(&self.before)?,
                parse(&self.check)?,
                self.position,
                self.name.as_deref(),
                programs.context("expected complete H90 references")?,
            );
        }
        let plan = installer.qc_plan_with_programs(
            parse(&self.before)?,
            parse(&self.check)?,
            self.position,
            self.name.as_deref(),
            programs,
        )?;
        Ok(plan)
    }
}

impl QcReview {
    fn review(self) -> Result<Value> {
        let parse = |p: &Path| archive::checked(p)?.qc();
        let plan = self.inputs.plan()?;
        let plan = if let Some(path) = self.vacant {
            plan.with_vacant(&archive::checked(&path)?.vacant()?)?
        } else {
            plan
        };
        if let Some(path) = self.inspect_working {
            return plan.inspect_working(
                self.plan_id.as_deref().context("missing plan ID")?,
                &archive::checked(&path)?.vacant()?,
            );
        }
        if let (Some(post), Some(away), Some(recalled)) = (self.after, self.away, self.recalled) {
            return plan.compare_recall(
                self.plan_id.as_deref().context("missing plan ID")?,
                &parse(&post)?,
                &parse(&away)?,
                &parse(&recalled)?,
            );
        }
        if self.stage.is_some() || self.verify.is_some() {
            let staged = plan.stage(self.plan_id.as_deref().context("missing plan ID")?)?;
            let create = self.stage.is_some();
            return candidates(
                self.stage.or(self.verify),
                create,
                staged.report,
                staged.files,
            );
        }
        ensure!(
            self.plan_id.is_none(),
            "use --plan-id with --stage, --verify or --after"
        );
        Ok(plan.report().clone())
    }
}

impl Command {
    pub fn run(self) -> Result<()> {
        let result = match self {
            Self::QcCatalogDiff {
                input,
                before,
                after,
                require_stable,
            } => {
                let source = input.open()?;
                let open = |path: &Path| -> Result<Vec<u8>> {
                    if path.is_dir() {
                        Ok(archive::checked(path)?.qc_catalog()?.to_vec())
                    } else {
                        read(path)
                    }
                };
                let result = source.qc_catalog_diff(&open(&before)?, &open(&after)?)?;
                ensure!(
                    !require_stable || result["stable_for_source_review"] == true,
                    "QC catalog or source layout requires review. Inspect again without --require-stable"
                );
                result
            }
            Self::Readiness {
                input,
                capture,
                blank,
                playlist,
            } => {
                let source = input.open()?;
                let qc = capture
                    .as_deref()
                    .map(|p| archive::checked(p)?.qc())
                    .transpose()?;
                let h90 = playlist.as_deref().map(playlist_capture).transpose()?;
                let start = blank
                    .as_deref()
                    .map(|p| archive::checked(p)?.vacant())
                    .transpose()?;
                source.readiness(qc.as_ref(), h90.as_ref(), start.as_ref())?
            }
            Self::Trial {
                source,
                preset,
                qc_name,
                on_load_slot,
                on_load_name,
                manual_slot,
                manual_name,
                output,
            } => {
                let session = super::Selection {
                    source,
                    preset,
                    manual: false,
                }
                .open()?;
                let detached = session.trial(
                    &qc_name,
                    (on_load_slot, &on_load_name),
                    manual_slot.zip(manual_name.as_deref()),
                )?;
                let create = output.out.is_some();
                candidates(
                    output.out.or(output.verify),
                    create,
                    detached.report,
                    detached.files,
                )?
            }
            Self::QcPlan(args) => args.review()?,
            Self::PairedPlan {
                input,
                before,
                check,
                position,
                playlist,
                allow_slot,
                init_sha256,
                simulate,
            } => {
                let policy = Policy {
                    allowed: allow_slot.iter().copied().collect(),
                    init_sha256,
                };
                ensure!(
                    policy.allowed.len() == allow_slot.len(),
                    "duplicate allowed slot"
                );
                input.open()?.paired_plan(
                    archive::checked(&before)?.qc()?,
                    archive::checked(&check)?.qc()?,
                    position,
                    &playlist_capture(&playlist)?,
                    &policy,
                    simulate.as_deref(),
                )?
            }
            Self::QcAudit {
                input,
                before,
                after,
                away,
                recalled,
                position,
                name,
            } => {
                let parse = |p: &Path| archive::checked(p)?.qc();
                input.open()?.qc_audit(
                    &parse(&before)?,
                    &parse(&after)?,
                    &parse(&away)?,
                    &parse(&recalled)?,
                    position,
                    name.as_deref(),
                )?
            }
            Self::QcCheckpoint { input, qc, capture } => {
                let installer = input.open()?;
                if let Some(path) = capture {
                    let verified = archive::checked(&path)?;
                    let mut result = installer.qc_checkpoint(verified.checkpoint_grid()?)?;
                    result["archive_fingerprint"] = verified.fingerprint.into();
                    result
                } else {
                    installer.qc_checkpoint(&read(&qc.context("missing QC checkpoint input")?)?)?
                }
            }
            Self::QcHistory {
                input,
                position,
                capture,
            } => input.open()?.qc_history(
                position,
                capture.iter().map(|dir| archive::checked(dir)?.qc()),
            )?,
            Self::QcMigration { input, qc, capture } => {
                let installer = input.open()?;
                if let Some(path) = capture {
                    installer.qc_migration_capture(&archive::checked(&path)?.qc()?)?
                } else {
                    installer.qc_migration(&read(&qc.context("missing QC input")?)?)?
                }
            }
            Self::Rehearse {
                input,
                output,
                qc_position,
            } => {
                let saved = input.open()?.rehearse(qc_position)?;
                let create = output.out.is_some();
                candidates(
                    output.out.or(output.verify),
                    create,
                    saved.report,
                    saved.files,
                )?
            }
            Self::H90Rehearse { input, output } => {
                let saved = input.open()?.rehearse_h90()?;
                candidates(
                    output.out.clone().or(output.verify),
                    output.out.is_some(),
                    saved.report,
                    saved.files,
                )?
            }
            Self::H90AuditRequest {
                playlist,
                slot,
                request,
                program,
            } => playlist_capture(&playlist)?.audit_request(
                slot,
                &read(&program)?,
                &read(&request)?,
            )?,
            Self::H90Target {
                identity,
                effects,
                playlist,
            } => {
                let profile = DeviceProfile::decode(&read(&identity)?, &read(&effects)?)?;
                if let Some(path) = playlist {
                    playlist_capture(&path)?
                        .with_profile(profile)?
                        .inventory()?
                } else {
                    profile.overview()
                }
            }
            Self::Inventory { playlist } => playlist_capture(&playlist)?.inventory()?,
            Self::H90References {
                input,
                playlist,
                working,
            } => {
                ensure!(working.len() < 99, "use at most 98 additional observations");
                let source = input.open()?;
                let saved = playlist_capture(&playlist)?;
                let extra = working
                    .iter()
                    .map(|p| playlist_capture(p))
                    .collect::<Result<Vec<_>>>()?;
                source.h90_references(&saved, &extra)?
            }
            Self::H90Plan(args) => args.review()?,
        };
        println!("{}", serde_json::to_string_pretty(&result)?);
        Ok(())
    }
}
