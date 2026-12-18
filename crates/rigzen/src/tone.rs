//! A single editable definition and a private session. No device access
//! follows from opening a document, a session or an MCP connection.
use crate::{archive, read, write_new};
use anyhow::{Context, Result, ensure};
use clap::{Args, Subcommand};
use rigzen_core::qc::Catalog;
use rigzen_core::source::Adjustment as Change;
use rigzen_core::tone::{self, MicMap, Simulation, Tone};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};

mod assistant;
mod catalog_device;
mod catalog_save;
mod device;
mod h90;
mod offline;
mod revise;
use offline::{Offline, Recipe};

#[derive(Subcommand)]
pub enum Action {
    /// Discover QC models by ID or H90 algorithms by name and their editable controls.
    Models {
        id: Option<u32>,
        /// Use offline draft settings from a versioned QC catalog.
        #[arg(long,conflicts_with_all=["capture","mic_map","h90"])]
        catalog: Option<PathBuf>,
        /// Include a compatible local QC file inventory.
        #[arg(long, requires = "catalog")]
        library: Option<PathBuf>,
        /// Overlay measured settings from private QC model trials. Repeat for multiple runs.
        #[arg(long, requires = "catalog")]
        evidence: Vec<PathBuf>,
        /// Discover H90 effects instead of QC blocks.
        #[arg(long, conflicts_with_all=["id","mic_map"])]
        h90: bool,
        /// Limit H90 results to one algorithm.
        #[arg(long, requires = "h90")]
        algorithm: Option<String>,
        /// Optional private target archive for declared defaults and active controls.
        #[arg(long)]
        capture: Option<PathBuf>,
        /// Optional operator-supplied rigzen.mics YAML or JSON for shared factory microphone choices.
        #[arg(long)]
        mic_map: Option<PathBuf>,
    },
    /// Print a complete standalone YAML example, or create a new file.
    Example {
        /// Show a standalone H90 program.
        #[arg(long)]
        h90: bool,
        /// Show a sparse H90 working change.
        #[arg(long, requires = "h90")]
        working: bool,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Validate YAML or JSON, including ranges, scopes, signal path and encoding.
    Check {
        file: PathBuf,
        /// Check a whole catalog draft independently and return standalone QC YAML only if all settings pass.
        #[arg(long, requires = "catalog")]
        reviewed: bool,
        /// Validate a QC catalog draft without a target or native encoding.
        #[arg(long,conflicts_with_all=["capture","mic_map"])]
        catalog: Option<PathBuf>,
        /// Require exact compatible file names against the private QC library.
        #[arg(long, requires = "catalog")]
        library: Option<PathBuf>,
        /// For a new H90 program, prefer reversible whole values only on omitted working controls.
        #[arg(long, conflicts_with_all=["capture","mic_map","catalog"])]
        editable_defaults: bool,
        /// Print the normalized standalone YAML instead of JSON.
        #[arg(long)]
        yaml: bool,
        /// Optional operator-supplied rigzen.mics YAML or JSON for shared factory microphone choices.
        #[arg(long)]
        mic_map: Option<PathBuf>,
        /// Check all required QC model and control declarations in a verified target archive.
        #[arg(long)]
        capture: Option<PathBuf>,
    },
    /// Revise one or more QC or H90 controls offline. Print the result without overwriting the file.
    Adjust(revise::Adjustment),
    /// Model one player adjustment in a QC or H90 simulation. No device access or change to accepted YAML.
    SimulateTurn(revise::Turn),
    /// Calculate changes without applying them. Defaults to a simulated empty QC.
    Preview(Iteration),
    /// Apply only the computed changes to a single working grid.
    Apply(Iteration),
    /// Complete a missing final QC catalog read after fully recorded changes. Never sends edits.
    Confirm(Iteration),
    /// Review a separate save. QC saves include recall. H90 saves never switch programs.
    Save(Iteration),
    /// Review leaving just this verified, unsaved catalog trial for its original blank.
    Discard(Iteration),
    /// Verify a working session or save from local evidence only.
    Status {
        #[arg(long)]
        session: PathBuf,
        /// Revalidate a QC draft or working session against its original catalog.
        #[arg(long)]
        catalog: Option<PathBuf>,
        #[arg(long, requires = "catalog")]
        library: Option<PathBuf>,
        /// Replay the same private model trials as the original session.
        #[arg(long, requires = "catalog")]
        evidence: Vec<PathBuf>,
    },
    /// Start an offline assistant, or attach to one explicitly approved editing session.
    Mcp {
        /// Rehearse H90 edits entirely in memory with no session folder or device.
        #[arg(long, requires="h90",conflicts_with_all=["capture","session","device","muted","approve","allow_inserts","mic_map","catalog"])]
        simulate: bool,
        /// Attach to an H90 session or use a local H90 target for offline discovery.
        #[arg(long, conflicts_with = "mic_map")]
        h90: bool,
        /// Search this private QC catalog and use it in a draft or attached session.
        #[arg(long, conflicts_with_all=["capture","h90","mic_map","allow_inserts"])]
        catalog: Option<PathBuf>,
        /// Allow private capture and IR searches using tone_catalog with assets=true.
        #[arg(long, requires = "catalog")]
        library: Option<PathBuf>,
        /// Overlay measured settings from private QC model trials. Repeat for multiple runs.
        #[arg(long, requires = "catalog")]
        evidence: Vec<PathBuf>,
        /// Optional verified local catalog for simulation.
        #[arg(long, conflicts_with = "session")]
        capture: Option<PathBuf>,
        /// Optional operator-supplied rigzen.mics YAML or JSON for shared factory microphone choices.
        #[arg(long)]
        mic_map: Option<PathBuf>,
        /// Attach only to this already applied, unsaved session.
        #[arg(long, requires = "device")]
        session: Option<PathBuf>,
        /// Authorize live previews and settings for one hour on Windows.
        #[arg(long,requires_all=["session","muted","approve"])]
        device: bool,
        /// Confirm monitoring is muted for edits.
        #[arg(long, requires = "device")]
        muted: bool,
        #[command(flatten)]
        isolation: Monitoring,
        /// Also authorize inserting blocks into empty QC cells on the current route.
        #[arg(long,requires_all=["device","session","muted","approve"],conflicts_with="h90")]
        allow_inserts: bool,
        /// Operator-approved start_id for the same active session.
        #[arg(long, requires = "device")]
        approve: Option<String>,
    },
}

#[derive(Args, Default, Clone, Copy)]
pub struct Monitoring {
    /// Confirm both QC XLR outputs are physically disconnected.
    #[arg(long, requires = "catalog", conflicts_with = "simulate")]
    xlr_disconnected: bool,
    /// Confirm connected QC headphones cannot play.
    #[arg(long, requires = "catalog", conflicts_with = "simulate")]
    headphones_off: bool,
}

impl Monitoring {
    fn declarations(self) -> rigzen_core::qc::sweep::Isolation {
        rigzen_core::qc::sweep::Isolation {
            xlr_disconnected: self.xlr_disconnected,
            headphones_off: self.headphones_off,
            h90_slot: None,
        }
    }

    fn any(self) -> bool {
        self.xlr_disconnected || self.headphones_off
    }
}

#[derive(Args)]
pub struct Iteration {
    /// A rigzen.tone or rigzen.h90 YAML or JSON document.
    file: PathBuf,
    /// Use a private QC catalog. Only explicit --device can open the QC.
    #[arg(long,conflicts_with_all=["capture","mic_map","h90_slot","confirm_active"])]
    catalog: Option<PathBuf>,
    #[arg(long, requires = "catalog")]
    library: Option<PathBuf>,
    /// Verify settings with private model trial evidence. Repeat for multiple runs.
    #[arg(long, requires = "catalog")]
    evidence: Vec<PathBuf>,
    #[command(flatten)]
    isolation: Monitoring,
    /// Preview against a local H90 target, without opening any devices.
    #[arg(long, conflicts_with_all=["session","device","simulate","approve","muted","mic_map"])]
    capture: Option<PathBuf>,
    /// H90 save only. Review one persistent import to a verified inactive INIT.
    #[arg(long,value_parser=clap::value_parser!(u8).range(1..=99),requires="device",conflicts_with_all=["position","mic_map"])]
    h90_slot: Option<u8>,
    /// H90 save execution only. Pedal idle, editors closed and no unsaved changes.
    #[arg(long,requires_all=["h90_slot","approve","muted"])]
    confirm_clean: bool,
    /// H90 only. Explicitly replace the selected save with the accepted working edit.
    #[arg(long,value_parser=clap::value_parser!(u8).range(2..=99),requires_all=["device","approve","muted"],
        conflicts_with_all=["capture","h90_slot","confirm_clean","position","mic_map"])]
    confirm_active: Option<u8>,
    /// Optional operator-supplied rigzen.mics YAML or JSON for shared factory microphone choices.
    #[arg(long)]
    mic_map: Option<PathBuf>,
    /// One private session directory, outside version control.
    #[arg(long)]
    session: Option<PathBuf>,
    /// Use an isolated simulation. Never opens devices.
    #[arg(long, conflicts_with_all = ["device", "muted", "position"])]
    simulate: bool,
    /// Explicit Windows hardware access. Never inferred from a session or definition.
    #[arg(long, requires = "session", conflicts_with = "simulate")]
    device: bool,
    /// Starting QC preview only. Zero-based blank position in the current setlist.
    #[arg(long, requires = "device")]
    position: Option<u8>,
    /// Confirm muted monitoring for the authorized device operation.
    #[arg(long, requires = "device")]
    muted: bool,
    /// Session start_id, exact preview_id for catalog revisions, save_id or discard_id.
    /// Optional preview_id in simulation.
    #[arg(long)]
    approve: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Task {
    Preview,
    Apply,
    Confirm,
    Save,
    Discard,
}

fn catalog(capture: Option<PathBuf>) -> Result<Option<Vec<u8>>> {
    capture
        .map(|path| Ok(archive::checked(&path)?.qc_catalog()?.to_owned()))
        .transpose()
}

fn microphones(path: Option<&Path>) -> Result<MicMap> {
    path.map(|p| MicMap::parse(&read(p)?))
        .transpose()
        .map(Option::unwrap_or_default)
}

fn snapshot(path: Option<&Path>, library: Option<&Path>) -> Result<Option<Catalog>> {
    path.map(|p| {
        let c = Catalog::load(&read(p)?)?;
        if let Some(file) = library {
            c.with_library(&read(file)?)
        } else {
            Ok(c)
        }
    })
    .transpose()
}

fn simulation(dir: &Path, catalog: Option<&Catalog>) -> Result<(Offline, usize)> {
    if !dir.try_exists()? {
        return Ok((Offline::open(None, catalog)?, 0));
    }
    ensure!(
        fs::symlink_metadata(dir)?.is_dir(),
        "use a dedicated tone simulation folder"
    );
    let mut entries = fs::read_dir(dir)?
        .map(|e| e.map(|entry| entry.file_name()))
        .collect::<std::io::Result<Vec<_>>>()?;
    entries.sort();
    ensure!(
        !entries.is_empty() && entries.len() <= 999999,
        "unexpected or empty simulation folder"
    );
    for (i, name) in entries.iter().enumerate() {
        ensure!(
            name.to_str() == Some(&format!("sim-{:06}.json", i + 1)),
            "unexpected session member. Use a separate simulation folder"
        );
    }
    let last = dir.join(entries.last().unwrap());
    ensure!(
        fs::symlink_metadata(&last)?.is_file(),
        "expected a regular simulation checkpoint"
    );
    let doc: Value = serde_json::from_slice(&read(&last)?)?;
    let restored = Offline::open(Some(&doc), catalog)?;
    ensure!(
        doc["revision"].as_u64()
            == Some((entries.len() - usize::from(doc["saved"] == true)) as u64),
        "simulation revision mismatch"
    );
    Ok((restored, entries.len()))
}

fn record_simulation(
    dir: &Path,
    catalog: Option<&Catalog>,
    count: usize,
    before: Value,
    after: Value,
) -> Result<()> {
    if before != after {
        ensure!(count < 999999, "simulation checkpoint limit reached");
        ensure!(
            Offline::open(Some(&after), catalog)?.snapshot()? == after,
            "cannot restore the simulated settings"
        );
        if count == 0 {
            fs::create_dir(dir).context("creating simulation folder")?;
        }
        let member = dir.join(format!("sim-{:06}.json", count + 1));
        write_new(&member, &serde_json::to_vec(&after)?)?;
        ensure!(
            simulation(dir, catalog)?.0.snapshot()? == after,
            "simulation checkpoint failed verification"
        );
    }
    Ok(())
}

impl Iteration {
    fn run(mut self, task: Task) -> Result<Value> {
        ensure!(
            task != Task::Confirm
                || (self.catalog.is_some()
                    && self.device
                    && self.position.is_none()
                    && !self.muted
                    && self.approve.is_none()),
            "confirm requires --catalog, --session and --device with no selection or write permissions"
        );
        ensure!(
            task != Task::Discard || (self.catalog.is_some() && !self.simulate),
            "discard requires a verified QC catalog session"
        );
        let bytes = read(&self.file)?;
        if h90::Patch::recognizes(&bytes) {
            ensure!(self.catalog.is_none(), "--catalog requires a QC document");
            return h90::run(&self, task, &bytes);
        }
        ensure!(
            self.h90_slot.is_none()
                && self.capture.is_none()
                && !self.confirm_clean
                && self.confirm_active.is_none(),
            "H90 options require a rigzen.h90 document"
        );
        let book = snapshot(self.catalog.as_deref(), self.library.as_deref())?
            .map(|c| crate::qc_catalog::with_evidence(c, std::mem::take(&mut self.evidence)))
            .transpose()?;
        let catalog = book.as_ref();
        let tone = Recipe::parse(&bytes, &microphones(self.mic_map.as_deref())?, catalog)?;
        if let (Some(c), Some(dir)) = (catalog, self.session.as_deref())
            && (self.device || catalog_device::exists(dir)?)
        {
            ensure!(!self.simulate, "use a separate catalog simulation folder");
            return catalog_device::run(&self, task, dir, tone.draft()?, c);
        }
        ensure!(
            task != Task::Discard && !self.isolation.any(),
            "expected a verified QC catalog session"
        );
        if let Some(dir) = self.session.as_deref()
            && (self.device || (!self.simulate && device::exists(dir)?))
        {
            return device::run(&self, task, dir, tone.reviewed()?);
        }
        ensure!(
            task == Task::Preview || self.simulate,
            "choose --simulate explicitly for offline changes"
        );
        ensure!(
            task == Task::Apply || self.approve.is_none(),
            "--approve applies only to a previewed change"
        );
        let Some(dir) = &self.session else {
            ensure!(
                task == Task::Preview,
                "supply --session with a private folder name"
            );
            return Offline::open(None, catalog)?.preview(&tone);
        };
        let (mut qc, count) = simulation(dir, catalog)?;
        let before = qc.snapshot()?;
        let result = match task {
            Task::Preview => return qc.preview(&tone),
            Task::Apply => qc.apply(&tone, self.approve.as_deref())?,
            Task::Save => qc.save(&tone, catalog)?,
            Task::Confirm => anyhow::bail!("cannot confirm a simulated catalog revision"),
            Task::Discard => anyhow::bail!("cannot discard a simulation"),
        };
        record_simulation(dir, catalog, count, before, qc.snapshot()?)?;
        Ok(result)
    }
}

impl Action {
    pub fn run(self) -> Result<()> {
        let response = match self {
            Self::Models {
                library,
                id,
                catalog: book,
                evidence,
                h90,
                algorithm,
                capture,
                mic_map,
            } => {
                if h90 {
                    h90::models(algorithm.as_deref(), capture.as_deref())?
                } else if let Some(c) = snapshot(book.as_deref(), library.as_deref())? {
                    crate::qc_catalog::with_evidence(c, evidence)?.tone_models(id)?
                } else {
                    tone::discover_with_mics(
                        id,
                        catalog(capture)?.as_deref(),
                        &microphones(mic_map.as_deref())?,
                    )?
                }
            }
            Self::Example { out, h90, working } => {
                let text = if h90 {
                    let s = if working {
                        h90::format::WORKING
                    } else {
                        h90::format::EXAMPLE
                    };
                    h90::Patch::parse(s.as_bytes())?;
                    s
                } else {
                    Tone::parse(tone::EXAMPLE.as_bytes())?;
                    tone::EXAMPLE
                };
                if let Some(p) = out {
                    write_new(&p, text.as_bytes())?;
                } else {
                    print!("{text}");
                }
                return Ok(());
            }
            Self::Check {
                file,
                library,
                reviewed,
                editable_defaults,
                catalog: book,
                yaml,
                mic_map,
                capture,
            } => {
                let bytes = read(&file)?;
                if h90::Patch::recognizes(&bytes) {
                    ensure!(
                        capture.is_none() && mic_map.is_none() && book.is_none(),
                        "use tone preview --capture for H90 observations"
                    );
                    let (t, report) = h90::Patch::check_document(&bytes, editable_defaults)?;
                    if yaml {
                        print!("{}", t.yaml()?);
                        return Ok(());
                    }
                    report
                } else {
                    ensure!(
                        !editable_defaults,
                        "--editable-defaults requires an H90 program"
                    );
                    let t = Recipe::parse(
                        &bytes,
                        &microphones(mic_map.as_deref())?,
                        snapshot(book.as_deref(), library.as_deref())?.as_ref(),
                    )?;
                    let checked = if reviewed {
                        t.reviewed_definition()?
                    } else {
                        t.check(catalog(capture)?.as_deref())?
                    };
                    if yaml {
                        if reviewed {
                            print!(
                                "{}",
                                checked["yaml"].as_str().context("missing reviewed YAML")?
                            );
                        } else {
                            print!("{}", t.yaml()?);
                        }
                        return Ok(());
                    }
                    checked
                }
            }
            Self::Adjust(args) => return args.run(),
            Self::SimulateTurn(args) => args.run()?,
            Self::Preview(args) => args.run(Task::Preview)?,
            Self::Apply(args) => args.run(Task::Apply)?,
            Self::Confirm(args) => args.run(Task::Confirm)?,
            Self::Save(args) => args.run(Task::Save)?,
            Self::Discard(args) => args.run(Task::Discard)?,
            Self::Status {
                library,
                session,
                catalog: book,
                evidence,
            } => {
                ensure!(session.try_exists()?, "session does not exist");
                if let Some(c) = snapshot(book.as_deref(), library.as_deref())? {
                    let c = crate::qc_catalog::with_evidence(c, evidence)?;
                    if catalog_device::exists(&session)? {
                        catalog_device::status(&session, &c)?
                    } else {
                        simulation(&session, Some(&c))?.0.snapshot()?
                    }
                } else if catalog_device::exists(&session)? {
                    anyhow::bail!(
                        "supply the original --catalog, library and evidence for this QC session"
                    )
                } else if h90::exists(&session)? {
                    h90::status(&session)?
                } else if device::exists(&session)? {
                    device::status(&session)?
                } else {
                    simulation(&session, None)?.0.status()?
                }
            }
            Self::Mcp {
                catalog: book,
                library,
                evidence,
                h90,
                simulate,
                capture,
                mic_map,
                session,
                device,
                muted,
                isolation,
                allow_inserts,
                approve,
            } => {
                if h90 {
                    return assistant::serve_h90(
                        capture, simulate, session, device, muted, approve,
                    );
                }
                let mics = microphones(mic_map.as_deref())?;
                return match (session, device, muted, approve) {
                    (None, false, false, None) => {
                        ensure!(
                            !isolation.any(),
                            "monitoring declarations require an attached QC session"
                        );
                        let target = catalog(capture)?;
                        let discovery = match snapshot(book.as_deref(), library.as_deref())? {
                            Some(c) => Some(crate::qc_catalog::with_evidence(c, evidence)?),
                            None => target
                                .as_deref()
                                .map(rigzen_core::qc::Catalog::from_target)
                                .transpose()?,
                        };
                        assistant::serve(target, mics, None, discovery)
                    }
                    (Some(dir), true, true, Some(id)) if capture.is_none() => {
                        if let Some(c) = snapshot(book.as_deref(), library.as_deref())? {
                            let c =
                                std::sync::Arc::new(crate::qc_catalog::with_evidence(c, evidence)?);
                            let editor = catalog_device::Editor::attach(
                                dir,
                                id,
                                c.clone(),
                                isolation.declarations(),
                            )?;
                            return assistant::serve_catalog(editor, c);
                        }
                        let (editor, data) = device::Editor::attach(dir, id, allow_inserts)?;
                        assistant::serve(Some(data), mics, Some(editor), None)
                    }
                    _ => anyhow::bail!("incomplete or mixed MCP authorization"),
                };
            }
        };
        println!("{}", serde_json::to_string_pretty(&response)?);
        ensure!(
            response["format"] != "rigzen.tone.interrupted",
            "incomplete session evidence. Any last_verified definition is historical only. Do not repeat the operation"
        );
        Ok(())
    }
}
