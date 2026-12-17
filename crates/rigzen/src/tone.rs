//! A single editable definition and a private session. No device access
//! follows from opening a document, a session or an MCP connection.
use crate::{archive, read, write_new};
use anyhow::{Context, Result, ensure};
use clap::{Args, Subcommand};
use rigzen_core::tone::{self, MicMap, Simulation, Tone};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};

mod assistant;
mod device;

#[derive(Subcommand)]
pub enum Action {
    /// Inspect supported QC models. Give an ID for exact YAML keys and capabilities.
    Models {
        id: Option<u32>,
        /// Optional previously verified QC target archive for declared defaults.
        #[arg(long)]
        capture: Option<PathBuf>,
        /// Optional private rigzen.mics YAML or JSON for cabinet-specific lookup.
        #[arg(long)]
        mic_map: Option<PathBuf>,
    },
    /// Print a complete standalone YAML example, or create a new file.
    Example {
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Validate YAML or JSON, including ranges, scopes, signal path and encoding.
    Check {
        file: PathBuf,
        /// Print the normalized standalone YAML instead of JSON.
        #[arg(long)]
        yaml: bool,
        /// Optional private rigzen.mics YAML or JSON for cabinet-specific lookup.
        #[arg(long)]
        mic_map: Option<PathBuf>,
        /// Optional previously verified target catalog for candidate levels.
        #[arg(long)]
        capture: Option<PathBuf>,
    },
    /// Calculate changes without applying them. Defaults to a simulated empty QC.
    Preview(Iteration),
    /// Apply only the computed changes to a single working grid.
    Apply(Iteration),
    /// Save once and verify by recall. Separate from all editing permissions.
    Save(Iteration),
    /// Show the last completed revision offline.
    Status {
        #[arg(long)]
        session: PathBuf,
    },
    /// Start the offline tone assistant, or explicitly attach to an active QC editing session.
    Mcp {
        /// Optional verified local catalog for simulation.
        #[arg(long, conflicts_with = "session")]
        capture: Option<PathBuf>,
        /// Optional private rigzen.mics YAML or JSON for cabinet-specific lookup.
        #[arg(long)]
        mic_map: Option<PathBuf>,
        /// Attach only to this already applied, unsaved session.
        #[arg(long, requires = "device")]
        session: Option<PathBuf>,
        /// Authorize live previews and settings only for one hour, on Windows.
        #[arg(long,requires_all=["session","muted","approve"])]
        device: bool,
        /// Confirm monitoring is muted for edits.
        #[arg(long, requires = "device")]
        muted: bool,
        /// Operator-approved start_id for the same active session.
        #[arg(long, requires = "device")]
        approve: Option<String>,
    },
}

#[derive(Args)]
pub struct Iteration {
    /// A standalone rigzen.tone YAML or JSON document.
    file: PathBuf,
    /// Optional private rigzen.mics YAML or JSON for cabinet-specific lookup.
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
    /// Approved start_id for this editing session, or a separate save_id for CREATE and recall.
    /// Optional preview_id in simulation.
    #[arg(long)]
    approve: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Task {
    Preview,
    Apply,
    Save,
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

fn simulation(dir: &Path) -> Result<(Simulation, usize)> {
    if !dir.try_exists()? {
        return Ok((Simulation::default(), 0));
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
    let restored = Simulation::restore(&doc)?;
    ensure!(
        doc["revision"].as_u64()
            == Some((entries.len() - usize::from(doc["saved"] == true)) as u64),
        "simulation revision mismatch"
    );
    Ok((restored, entries.len()))
}

impl Iteration {
    fn run(self, task: Task) -> Result<Value> {
        let tone =
            Tone::parse_with_mics(&read(&self.file)?, &microphones(self.mic_map.as_deref())?)?;
        if let Some(dir) = self.session.as_deref()
            && (self.device || (!self.simulate && device::exists(dir)?))
        {
            return device::run(&self, task, dir, &tone);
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
            return Simulation::default().preview(&tone);
        };
        let (mut qc, count) = simulation(dir)?;
        let before = qc.snapshot()?;
        let result = match task {
            Task::Preview => return qc.preview(&tone),
            Task::Apply => qc.apply(&tone, self.approve.as_deref())?,
            Task::Save => qc.save(&tone)?,
        };
        let after = qc.snapshot()?;
        if before != after {
            if count == 0 {
                fs::create_dir(dir).context("creating simulation folder")?;
            }
            let member = dir.join(format!("sim-{:06}.json", count + 1));
            write_new(&member, &serde_json::to_vec(&after)?)?;
            ensure!(
                simulation(dir)?.0.snapshot()? == after,
                "simulation checkpoint failed verification"
            );
        }
        Ok(result)
    }
}

impl Action {
    pub fn run(self) -> Result<()> {
        let response = match self {
            Self::Models {
                id,
                capture,
                mic_map,
            } => tone::discover_with_mics(
                id,
                catalog(capture)?.as_deref(),
                &microphones(mic_map.as_deref())?,
            )?,
            Self::Example { out } => {
                Tone::parse(tone::EXAMPLE.as_bytes())?;
                if let Some(p) = out {
                    write_new(&p, tone::EXAMPLE.as_bytes())?;
                } else {
                    print!("{}", tone::EXAMPLE);
                }
                return Ok(());
            }
            Self::Check {
                file,
                yaml,
                mic_map,
                capture,
            } => {
                let t = Tone::parse_with_mics(&read(&file)?, &microphones(mic_map.as_deref())?)?;
                if let Some(target) = catalog(capture)? {
                    t.check_catalog(&target)?;
                }
                if yaml {
                    print!("{}", t.yaml()?);
                    return Ok(());
                }
                t.check()?
            }
            Self::Preview(args) => args.run(Task::Preview)?,
            Self::Apply(args) => args.run(Task::Apply)?,
            Self::Save(args) => args.run(Task::Save)?,
            Self::Status { session } => {
                ensure!(session.try_exists()?, "session does not exist");
                if device::exists(&session)? {
                    device::status(&session)?
                } else {
                    simulation(&session)?.0.snapshot()?
                }
            }
            Self::Mcp {
                capture,
                mic_map,
                session,
                device,
                muted,
                approve,
            } => {
                let mics = microphones(mic_map.as_deref())?;
                return match (session, device, muted, approve) {
                    (None, false, false, None) => assistant::serve(catalog(capture)?, mics, None),
                    (Some(dir), true, true, Some(id)) if capture.is_none() => {
                        let (editor, data) = device::Editor::attach(dir, id)?;
                        assistant::serve(Some(data), mics, Some(editor))
                    }
                    _ => anyhow::bail!("incomplete or mixed MCP authorization"),
                };
            }
        };
        println!("{}", serde_json::to_string_pretty(&response)?);
        ensure!(
            response["format"] != "rigzen.tone.interrupted",
            "incomplete QC evidence. Any last_verified definition is historical only. Do not repeat the operation"
        );
        Ok(())
    }
}
