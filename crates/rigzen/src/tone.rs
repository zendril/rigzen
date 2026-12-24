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
pub(crate) use catalog_device::{
    SIDECHAIN_TRIAL, import_sidechain_trial, original_save, variation_save, with_reopen,
};
mod catalog_save;
mod device;
mod h90;
pub(crate) use h90::{library as h90_library, target_observation};
mod offline;
mod revise;
pub(crate) mod sound;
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
        /// Check an additional private .pgm90 reference file offline. Repeat for more files.
        #[arg(long, requires = "h90")]
        h90_reference: Vec<PathBuf>,
        /// Include verified H90 library examples for native draft construction.
        #[arg(long,requires_all=["h90","capture"])]
        h90_library: Option<PathBuf>,
        /// Optional private target archive for declared defaults and active controls.
        #[arg(long)]
        capture: Option<PathBuf>,
        /// Optional operator-supplied rigzen.mics YAML or JSON for shared factory microphone choices.
        #[arg(long)]
        mic_map: Option<PathBuf>,
    },
    /// Make a private, separately named draft from a complete H90 saved program.
    H90Adopt {
        /// Verified 99-program H90 target archive. Working edits are excluded.
        #[arg(long)]
        capture: PathBuf,
        #[arg(long,value_parser=clap::value_parser!(u8).range(1..=99))]
        slot: u8,
        #[arg(long)]
        name: String,
        /// Print only the variation. Keep it with its private archive.
        #[arg(long)]
        yaml: bool,
    },
    /// Resolve a complete H90 program offline or review a recorded live tone.
    H90Resolve {
        file: PathBuf,
        /// Checked library for a pinned draft or a recorded selection.
        #[arg(long)]
        h90_library: Option<PathBuf>,
        /// Private target archive for the pinned draft library.
        #[arg(long, requires = "h90_library", conflicts_with = "selection")]
        capture: Option<PathBuf>,
        /// Original selection journal for a rigzen.h90.live-tone.
        #[arg(long, requires = "h90_library", conflicts_with = "swap")]
        selection: Option<PathBuf>,
        /// Ordered revision and refresh journals for the selection.
        #[arg(long, requires = "selection")]
        history: Vec<PathBuf>,
        /// Review ID from before the final unchanged refresh.
        #[arg(long, requires = "history")]
        accept: Option<String>,
        /// Swap two registered effects only if every assignment can follow.
        #[arg(long)]
        swap: bool,
        /// Edit a resolved file with registered knobs, routing or a.assignments /
        /// b.assignments changes. Supply both expected and set for each controller.
        #[arg(long,conflicts_with_all=["selection","swap","h90_library"])]
        changes: Option<String>,
        /// Write accepted YAML to a new private file outside any journals.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Simulate H90 replacement, saved readback, recall and unchanged reapplication.
    H90Rehearse {
        file: PathBuf,
        /// A synthetic label, never a device identifier.
        #[arg(long, default_value = "replacement")]
        receiver: String,
    },
    /// Check or revise a rigzen.h90.draft arrangement without device access.
    H90Draft {
        file: PathBuf,
        /// Build from checked H90 library examples and verify the native round trip offline.
        #[arg(long,requires="capture",conflicts_with_all=["reviewed","trial_slot"])]
        h90_library: Option<PathBuf>,
        /// Rehearse one opt-in series trial against a verified INIT in the archive.
        #[arg(long, value_parser=clap::value_parser!(u8).range(1..=99),requires="capture",conflicts_with_all=["changes","reviewed","yaml"])]
        trial_slot: Option<u8>,
        /// Offline only. Rehearse on an assumed-clean copy if marker 1 is the sole blocker.
        #[arg(long, requires = "trial_slot")]
        simulate_clean: bool,
        /// Allow effect choices from this private H90 target archive.
        #[arg(long)]
        capture: Option<PathBuf>,
        /// Inline JSON list of at, control and value objects.
        #[arg(long)]
        changes: Option<String>,
        /// Also require independent validation as a standalone H90 program.
        #[arg(long)]
        reviewed: bool,
        /// Print the draft YAML, or standalone program YAML with --reviewed.
        #[arg(long)]
        yaml: bool,
    },
    /// Exercise all reviewed H90 programs and reversible controls offline.
    H90Regression {
        /// Compile every ordered combination offline, including explicitly unmapped copies.
        #[arg(long, requires = "h90_library")]
        all_pairs: bool,
        /// Prepare numbered private YAML cases for separately approved device tests.
        #[arg(long, requires = "h90_library")]
        cases: Option<PathBuf>,
        /// Rebuild examples from a checked H90 library, including parallel routing.
        #[arg(long, requires = "capture")]
        h90_library: Option<PathBuf>,
        /// Include a private native .pgm90 reference. Repeat for more files.
        #[arg(long)]
        h90_reference: Vec<PathBuf>,
        /// Also check a private target archive and its saved playlist.
        #[arg(long)]
        capture: Option<PathBuf>,
        /// Require this many algorithms, excluding Thru. Counts the archive when supplied.
        #[arg(long)]
        expect_algorithms: Option<usize>,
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
        /// Verify private model or microphone trials against this catalog.
        #[arg(long, requires = "catalog")]
        evidence: Vec<PathBuf>,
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
    /// Propose a catalog block insertion, move, replacement or removal offline.
    Chain(catalog_device::Chain),
    /// Inspect or explicitly approve a reversible sidechain trial on a new QC catalog session.
    QualifySidechain(catalog_device::QualifySidechain),
    /// Model one player adjustment in a QC or H90 simulation. No device access or change to accepted YAML.
    SimulateTurn(revise::Turn),
    /// Read a clean, selected QC preset into a protected session for a separate variation.
    Adopt(catalog_device::Adopt),
    /// Check a saved catalog tone or reopen it for in-place revisions on the selected QC.
    Reopen(Reopen),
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
    /// Resolve one applied QC definition to independent YAML using local evidence only.
    Resolve {
        #[arg(long)]
        session: PathBuf,
        /// Exact definition_id returned by apply or status.
        #[arg(long)]
        definition_id: String,
        #[arg(long)]
        catalog: Option<PathBuf>,
        #[arg(long, requires = "catalog")]
        library: Option<PathBuf>,
        #[arg(long, requires = "catalog")]
        evidence: Vec<PathBuf>,
        /// Create a new private YAML file if complete. Otherwise return the YAML in JSON.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Rebuild a QC-only rig twice on an isolated simulated replacement.
    Rehearse {
        file: PathBuf,
        /// Arbitrary simulation label, never a hardware identifier.
        #[arg(long, default_value = "replacement")]
        receiver: String,
        #[arg(long)]
        coros: Option<String>,
        /// Optional independent placement definition for comparing insertion defaults.
        #[arg(long)]
        defaults: Option<PathBuf>,
    },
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
        /// Precheck a private .pgm90 file for offline H90 discovery. Repeat for more files.
        #[arg(long, requires = "h90", conflicts_with_all = ["simulate", "session", "device"])]
        h90_reference: Vec<PathBuf>,
        /// Preload a verified private H90 library for offline native drafts.
        #[arg(long,requires_all=["h90","capture"],conflicts_with_all=["simulate","session","device"])]
        h90_library: Option<PathBuf>,
        /// Search this private QC catalog and use it in a draft or attached session.
        #[arg(long, conflicts_with_all=["capture","h90","mic_map"])]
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
        /// Attach to this applied or reopened editing session.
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
        /// Permit reviewed structural changes with matching isolated QC evidence.
        #[arg(long,requires_all=["catalog","device","session","muted","approve"])]
        allow_structure: bool,
        /// Permit reviewed links, split endpoints and verified shared splitter stereo revisions.
        #[arg(long,requires_all=["allow_inserts","catalog","device","session","muted","approve"])]
        allow_routing: bool,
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
    /// Save only. Opt in to an independently checked H90 series-pair trial from a draft.
    #[arg(long,requires="h90_slot",conflicts_with_all=["confirm_active","catalog","simulate","capture"])]
    trial_h90_pair: bool,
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
    /// Zero-based vacant QC position for a new preview or a separately named variation save.
    #[arg(long, requires = "session")]
    position: Option<u8>,
    /// Only for saving a reopened QC tone to a distinct, verified vacant position.
    #[arg(long, requires_all=["catalog","session","position"])]
    name: Option<String>,
    /// QC variation only. Full private H90 target already on the preserved load PC.
    #[arg(long,requires_all=["name","catalog","session","position"],conflicts_with="simulate")]
    paired_h90: Option<PathBuf>,
    /// QC Out reaches only this idle H90 on channel 1, PC 0 selects slot 1.
    /// Both editors closed. Loading a preset can discard unsaved H90 changes.
    #[arg(long,requires_all=["paired_h90","device","muted","approve"])]
    confirm_h90_path: bool,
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

pub(crate) fn snapshot(path: Option<&Path>, library: Option<&Path>) -> Result<Option<Catalog>> {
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

fn verified_snapshot(
    path: Option<&Path>,
    library: Option<&Path>,
    evidence: Vec<PathBuf>,
) -> Result<Option<Catalog>> {
    snapshot(path, library)?
        .map(|c| crate::qc_catalog::with_evidence(c, evidence))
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

#[derive(Args)]
pub struct Reopen {
    /// Final YAML or JSON from a verified QC catalog save or variation.
    file: PathBuf,
    /// Completed private save session. Keep its parent sessions in place.
    #[arg(long)]
    session: PathBuf,
    /// Same QC catalog and optional asset library as the saved session.
    #[arg(long)]
    catalog: PathBuf,
    #[arg(long)]
    library: Option<PathBuf>,
    /// Original model trial evidence. Repeat for multiple runs.
    #[arg(long)]
    evidence: Vec<PathBuf>,
    /// Check the selected preset on Scene A and start a private editing session. No QC writes.
    #[arg(long)]
    device: bool,
    /// Confirm both QC XLR outputs are physically disconnected.
    #[arg(long, requires = "device")]
    xlr_disconnected: bool,
    /// Confirm connected QC headphones cannot play.
    #[arg(long, requires = "device")]
    headphones_off: bool,
}

impl Reopen {
    fn run(self) -> Result<Value> {
        let catalog =
            verified_snapshot(Some(&self.catalog), self.library.as_deref(), self.evidence)?
                .context("reopen requires the original QC catalog")?;
        let draft = tone::Draft::parse(&read(&self.file)?, &catalog)?;
        let isolation = Monitoring {
            xlr_disconnected: self.xlr_disconnected,
            headphones_off: self.headphones_off,
        };
        catalog_device::reopen(
            &self.session,
            &catalog,
            &draft,
            self.device,
            isolation.declarations(),
        )
    }
}

impl Iteration {
    fn run(mut self, task: Task) -> Result<Value> {
        ensure!(
            self.name.is_none() || (task == Task::Save && !self.simulate),
            "--name is for saving a reopened QC variation only"
        );
        ensure!(
            self.position.is_none() || self.device || self.name.is_some(),
            "a starting QC position requires --device"
        );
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
        ensure!(
            self.paired_h90.is_none()
                || (task == Task::Save && self.device == self.confirm_h90_path),
            "live paired variation requires --confirm-h90-path after reviewing the H90 recall risk"
        );
        let bytes = read(&self.file)?;
        if self.trial_h90_pair {
            ensure!(
                task == Task::Save,
                "--trial-h90-pair is only available for tone save"
            );
            return h90::trial_save(&self, &bytes);
        }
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
        let book = verified_snapshot(
            self.catalog.as_deref(),
            self.library.as_deref(),
            std::mem::take(&mut self.evidence),
        )?;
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
                h90_library,
                h90_reference,
                capture,
                mic_map,
            } => {
                if h90 {
                    let report = h90::models(
                        algorithm.as_deref(),
                        capture.as_deref(),
                        h90_library.as_deref(),
                    )?;
                    h90::references(h90_reference)?.include(report, algorithm.as_deref())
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
            Self::H90Adopt {
                capture,
                slot,
                name,
                yaml,
            } => {
                let report = h90::adopt(&capture, slot, &name)?;
                if yaml {
                    print!("{}", report["yaml"].as_str().context("missing H90 YAML")?);
                    return Ok(());
                }
                report
            }
            Self::H90Resolve {
                file,
                h90_library,
                capture,
                selection,
                history,
                accept,
                swap,
                changes,
                out,
            } => {
                let bytes = read(&file)?;
                let mut report = if let Some(dir) = &selection {
                    let tone = rigzen_core::h90::install::LiveTone::parse(&bytes)?;
                    let library = h90_library
                        .as_deref()
                        .context("missing selection library")?;
                    let (session, lib) = crate::h90_live::open(&bytes, library, dir, &history)?;
                    session.resolve_program(&lib, &tone, accept.as_deref())?
                } else {
                    let observation = h90::target_observation(capture.as_deref())?;
                    let lib = h90::library(h90_library.as_deref(), observation.as_ref())?;
                    let edits = changes
                        .map(|s| Change::parse_list(s.as_bytes()))
                        .transpose()?;
                    h90::format::resolve_revision(&bytes, lib.as_ref(), swap, edits.as_deref())?
                };
                if let Some(path) = out {
                    let parent = path
                        .parent()
                        .filter(|p| !p.as_os_str().is_empty())
                        .unwrap_or(Path::new("."))
                        .canonicalize()?;
                    for dir in selection
                        .iter()
                        .chain(&history)
                        .chain(&capture)
                        .chain(&h90_library)
                    {
                        // A playlist library is supplied as its manifest.
                        // Keep the entire checked archive immutable.
                        let mut root = dir.canonicalize()?;
                        if root.is_file() {
                            root.pop();
                        }
                        ensure!(
                            !parent.starts_with(root),
                            "write the program outside H90 archives and journals"
                        );
                    }
                    let yaml = report
                        .as_object_mut()
                        .and_then(|o| o.remove("yaml"))
                        .context("review and accept the live tone before writing a program")?;
                    write_new(&path, yaml.as_str().context("missing H90 YAML")?.as_bytes())?;
                }
                report
            }
            Self::H90Rehearse { file, receiver } => {
                rigzen_core::sound::rehearse_h90(&read(&file)?, &receiver)?
            }
            Self::H90Draft {
                file,
                h90_library,
                trial_slot,
                simulate_clean,
                capture,
                changes,
                reviewed,
                yaml,
            } => {
                let report = h90::draft(
                    &read(&file)?,
                    capture.as_deref(),
                    changes.as_deref(),
                    reviewed,
                    trial_slot,
                    simulate_clean,
                    h90_library.as_deref(),
                )?;
                if yaml {
                    let key = if reviewed { "reviewed_yaml" } else { "yaml" };
                    print!("{}", report[key].as_str().context("missing H90 YAML")?);
                    return Ok(());
                }
                report
            }
            Self::H90Regression {
                all_pairs,
                cases,
                capture,
                h90_library,
                h90_reference,
                expect_algorithms,
            } => {
                let references = h90::references(h90_reference)?;
                references.include(
                    h90::regression(
                        capture.as_deref(),
                        expect_algorithms,
                        h90_library.as_deref(),
                        cases.as_deref(),
                        all_pairs,
                    )?,
                    None,
                )
            }
            Self::Example { out, h90, working } => {
                let text = if h90 {
                    let s = if working {
                        h90::format::WORKING
                    } else {
                        h90::format::EXAMPLE
                    };
                    h90::Patch::parse(s.as_bytes())?;
                    s.to_owned()
                } else {
                    tone::example()?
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
                evidence,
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
                        verified_snapshot(book.as_deref(), library.as_deref(), evidence)?.as_ref(),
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
            Self::Chain(args) => return args.run(),
            Self::QualifySidechain(args) => args.run()?,
            Self::SimulateTurn(args) => args.run()?,
            Self::Adopt(args) => args.run()?,
            Self::Reopen(args) => args.run()?,
            Self::Preview(args) => args.run(Task::Preview)?,
            Self::Apply(args) => args.run(Task::Apply)?,
            Self::Confirm(args) => args.run(Task::Confirm)?,
            Self::Save(args) => args.run(Task::Save)?,
            Self::Discard(args) => args.run(Task::Discard)?,
            Self::Resolve {
                session,
                definition_id,
                catalog,
                library,
                evidence,
                out,
            } => {
                ensure!(session.try_exists()?, "session does not exist");
                let book = verified_snapshot(catalog.as_deref(), library.as_deref(), evidence)?;
                let mut result = if catalog_device::exists(&session)? {
                    let c = book
                        .as_ref()
                        .context("supply the original QC catalog and evidence")?;
                    catalog_device::resolve(&session, c, &definition_id)?
                } else if device::exists(&session)? {
                    ensure!(book.is_none(), "unexpected catalog for this QC session");
                    device::resolve(&session, &definition_id)?
                } else {
                    ensure!(!h90::exists(&session)?, "resolve requires a QC session");
                    simulation(&session, book.as_ref())?
                        .0
                        .resolve(&definition_id)?
                };
                if let Some(path) = out
                    && let Some(yaml) = result.yaml.take()
                {
                    let parent = path
                        .parent()
                        .filter(|p| !p.as_os_str().is_empty())
                        .unwrap_or(Path::new("."));
                    ensure!(
                        !parent.canonicalize()?.starts_with(session.canonicalize()?),
                        "write the accepted sound outside the session folder"
                    );
                    write_new(&path, yaml.as_bytes())?;
                }
                serde_json::to_value(result)?
            }
            Self::Rehearse {
                file,
                receiver,
                coros,
                defaults,
            } => {
                let placement = defaults.as_deref().map(read).transpose()?;
                rigzen_core::sound::rehearse_qc(
                    &read(&file)?,
                    &receiver,
                    coros.as_deref(),
                    placement.as_deref(),
                )?
            }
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
                h90_reference,
                h90_library,
                simulate,
                capture,
                mic_map,
                session,
                device,
                muted,
                isolation,
                allow_inserts,
                allow_structure,
                allow_routing,
                approve,
            } => {
                if h90 {
                    return assistant::serve_h90(
                        capture,
                        simulate,
                        session,
                        device,
                        muted,
                        approve,
                        (h90::references(h90_reference)?, h90_library),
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
                                catalog_device::Permissions {
                                    allow_inserts,
                                    allow_structure,
                                    allow_routing,
                                },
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
