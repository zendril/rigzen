//! Operator-only input selection. The assistant gets a fixed offline report.
use super::*;
use crate::{archive, private_files};
use rigzen_core::sound::{
    deployment::{self, Device, Inventory, Scope},
    recovery::Review,
};
use std::fs;

#[derive(Args, Default, PartialEq)]
#[command(group(clap::ArgGroup::new("selection").args(["sound","device","setlist","collection"])))]
pub(super) struct Sources {
    /// Plan one logical sound and its prerequisites.
    #[arg(long)]
    sound: Option<String>,
    /// Limit proposed creations to one device. Other dependencies are checked only.
    #[arg(long,value_parser=["qc","h90"])]
    device: Option<String>,
    /// Plan one named QC setlist and its programs.
    #[arg(long)]
    setlist: Option<String>,
    /// Plan one named group and its dependencies.
    #[arg(long)]
    collection: Option<String>,
    #[command(flatten)]
    inputs: Prerequisites,
}

#[derive(Args, Default, PartialEq)]
struct Prerequisites {
    /// Private content-pinned asset manifest.
    #[arg(long)]
    assets: Option<PathBuf>,
    /// Source QC catalog for model and plugin checks.
    #[arg(long)]
    catalog: Option<PathBuf>,
    /// Destination QC catalog for model comparisons.
    #[arg(long)]
    target_catalog: Option<PathBuf>,
    /// Local QC library associated with the destination catalog.
    #[arg(long, requires = "target_catalog")]
    target_library: Option<PathBuf>,
    /// Optional proposed destination QC profile.
    #[arg(long)]
    qc_target: Option<PathBuf>,
    /// Optional proposed destination H90 profile.
    #[arg(long)]
    h90_target: Option<PathBuf>,
}

#[derive(Args)]
pub(super) struct Inputs {
    /// Versioned rigzen.deployment YAML or JSON.
    layout: PathBuf,
    #[command(flatten)]
    options: Options,
}

#[derive(Args)]
pub(super) struct Acceptance {
    /// Complete versioned rigzen.deployment YAML or JSON.
    layout: PathBuf,
    #[command(flatten)]
    inputs: Prerequisites,
    /// Recheck an existing private same-input audio comparison offline.
    #[arg(long)]
    audio_session: Option<PathBuf>,
}

impl Acceptance {
    pub(super) fn review(self) -> Result<Value> {
        let audio = self
            .audio_session
            .as_deref()
            .map(crate::audio::load)
            .transpose()?;
        self.inputs.load(&self.layout, |bytes, review, layout| {
            deployment::restore::acceptance(bytes, review, audio.as_ref(), |file| {
                member(layout, file)
            })
        })
    }
}

#[derive(Args)]
pub(super) struct Coverage {
    /// Optional deployment layout. Omit for the capability reference.
    layout: Option<PathBuf>,
    #[command(flatten)]
    options: Options,
}

#[derive(Args, Default, PartialEq)]
struct Options {
    #[command(flatten)]
    sources: Sources,
    /// Checked QC target archive. Repeat once per setlist.
    #[arg(long)]
    qc_capture: Vec<PathBuf>,
    /// Original paired rig-evidence index to replay against a later QC capture.
    #[arg(long,requires_all=["qc_capture","qc_source","qc_preset"])]
    qc_history: Option<PathBuf>,
    /// Unchanged collection index used for the historical installation.
    #[arg(long, requires = "qc_history")]
    qc_source: Option<PathBuf>,
    /// Installed preset key in the original collection.
    #[arg(long, requires = "qc_history")]
    qc_preset: Option<String>,
    /// Checked H90 target archive with a complete saved playlist.
    #[arg(long)]
    h90_capture: Option<PathBuf>,
    /// Prior corresponding H90 target archive for comparing managed drift.
    #[arg(long, requires = "h90_capture")]
    baseline_h90: Option<PathBuf>,
    /// Rehearse placement assuming all destinations are empty.
    #[arg(long,conflicts_with_all=["simulation","qc_capture","h90_capture"])]
    simulate_empty: bool,
    /// Explicit synthetic records for an offline comparison.
    #[arg(long,conflicts_with_all=["qc_capture","h90_capture"])]
    simulation: Option<PathBuf>,
}

impl Inputs {
    pub(super) fn review(self) -> Result<Value> {
        self.options.plan(&self.layout)
    }
}

impl Coverage {
    pub(super) fn review(mut self) -> Result<Value> {
        if let Some(layout) = self.layout {
            let mut plan = self.options.plan(&layout)?;
            return Ok(plan["configuration_coverage"].take());
        }
        let device = self.options.sources.device.take().map(device);
        ensure!(
            self.options == Options::default(),
            "supply a deployment layout for selection or evidence options"
        );
        Ok(deployment::capabilities(device))
    }
}

fn device(name: String) -> Device {
    if name == "qc" {
        Device::Qc
    } else {
        Device::H90
    }
}

impl Options {
    fn plan(self, layout: &Path) -> Result<Value> {
        let qc = self
            .qc_capture
            .iter()
            .map(|dir| archive::checked(dir)?.qc())
            .collect::<Result<Vec<_>>>()?;
        let playlist = |path: &Path| archive::checked(path)?.installation_playlist();
        let h90 = self.h90_capture.as_deref().map(playlist).transpose()?;
        let baseline = self.baseline_h90.as_deref().map(playlist).transpose()?;
        let mut inventory = if self.simulate_empty {
            Inventory::simulated_empty()
        } else if let Some(file) = self.simulation {
            Inventory::simulation(&private_files::read(&file)?)?
        } else {
            Inventory::archives(&qc, h90.as_ref(), baseline.as_ref())?
        };
        if let Some(index) = self.qc_history {
            let anchor = crate::rig_audit::Inputs::deployment_anchor(
                self.qc_source.context("missing original QC collection")?,
                self.qc_preset.context("missing original preset key")?,
                index,
            )?;
            inventory = inventory.with_qc_history(&anchor)?;
        }
        self.sources.load(layout, |bytes, scope, review, layout| {
            deployment::plan(bytes, scope, &inventory, review, |file| {
                member(layout, file)
            })
        })
    }
}

/// Components have passed the core portable-name checks. Match spelling
/// exactly even on case-insensitive volumes. Never follow a member link.
pub(crate) fn member(layout: &Path, relative: &str) -> Result<Vec<u8>> {
    let mut path = layout
        .parent()
        .context("missing deployment directory")?
        .to_owned();
    let mut parts = relative.split('/').peekable();
    while let Some(part) = parts.next() {
        let mut found = false;
        for entry in fs::read_dir(&path)? {
            if entry?.file_name() == part {
                found = true;
                break;
            }
        }
        ensure!(found, "missing deployment member {relative}");
        path.push(part);
        if parts.peek().is_some() {
            private_files::directory(&path, false)?;
        }
    }
    ensure!(path != layout, "deployment cannot include itself");
    private_files::read(&path)
}

impl Sources {
    pub(super) fn load<T>(
        self,
        layout: &Path,
        build: impl FnOnce(&[u8], Scope, &Review<'_>, &Path) -> Result<T>,
    ) -> Result<T> {
        let scope = if let Some(key) = self.sound {
            Scope::Sound(key)
        } else if let Some(name) = self.collection {
            Scope::Collection(name)
        } else if let Some(name) = self.setlist {
            Scope::Setlist(name)
        } else if let Some(name) = self.device {
            Scope::Device(device(name))
        } else {
            Scope::Rig
        };
        self.inputs.load(layout, |bytes, review, layout| {
            build(bytes, scope, review, layout)
        })
    }
}

impl Prerequisites {
    fn load<T>(
        self,
        layout: &Path,
        build: impl FnOnce(&[u8], &Review<'_>, &Path) -> Result<T>,
    ) -> Result<T> {
        let bytes = private_files::read(layout)?;
        let layout = layout.canonicalize()?;
        let qc_target = self.qc_target.as_deref().map(target).transpose()?;
        let h90_target = self.h90_target.as_deref().map(target).transpose()?;
        let catalog = tone::snapshot(self.catalog.as_deref(), None)?;
        let target_catalog = tone::snapshot(
            self.target_catalog.as_deref(),
            self.target_library.as_deref(),
        )?;
        let assets = self.assets.as_deref().map(recovery::assets).transpose()?;
        let review = Review {
            qc_target: qc_target.as_ref(),
            h90_target: h90_target.as_ref(),
            catalog: catalog.as_ref(),
            target_catalog: target_catalog.as_ref(),
            assets: assets.as_ref(),
        };
        build(&bytes, &review, &layout)
    }
}
