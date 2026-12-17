//! A model-only study can collect device defaults even when some settings
//! in the requested sound have no verified writer.
use super::{archive, live, observation};
use anyhow::{Context, Result, ensure};
use clap::{Args, ValueEnum};
use rigzen_core::qc::wire::StudyLayout;
use std::path::PathBuf;

#[derive(ValueEnum, Clone, Copy)]
enum Layout {
    /// Place only row 1 using a direct output.
    SingleRow,
    /// Connect populated rows 1 and 3 in series, without a split.
    LinkedSerial,
}

#[derive(Args)]
pub struct Study {
    #[command(flatten)]
    input: crate::source::install::Input,
    /// Two ordered clean QC target reads before selecting the vacant slot.
    #[arg(long)]
    before: PathBuf,
    #[arg(long)]
    check: PathBuf,
    /// Zero-based position within this setlist.
    #[arg(long)]
    position: u8,
    /// New study title for the private output only. Never written to the device.
    #[arg(long)]
    name: String,
    /// A typed test layout, independent of the source ports.
    #[arg(long, value_enum)]
    layout: Layout,
    /// Verified clean, unnamed observation after selecting the position.
    #[arg(long)]
    vacant: PathBuf,
    /// Apply only reviewed port and model requests. Never applies the original settings.
    #[arg(long,requires_all=["muted","build_id","out"],conflicts_with="verify")]
    execute: bool,
    /// Confirm muted monitoring. Blocks start at their factory levels.
    #[arg(long, requires = "execute")]
    muted: bool,
    /// Exact build ID of this model study.
    #[arg(long)]
    build_id: Option<String>,
    /// New private journal directory for this study.
    #[arg(long, requires = "execute")]
    out: Option<PathBuf>,
    /// Verify the complete study journal offline.
    #[arg(long,requires_all=["build_id","independent"])]
    verify: Option<PathBuf>,
    /// Later independent vacant-position read of the study grid.
    #[arg(long, requires = "verify")]
    independent: Option<PathBuf>,
    /// Export only the verified model defaults and study layout as a new standalone YAML.
    #[arg(long, requires = "verify")]
    defaults_out: Option<PathBuf>,
}

pub(super) fn finish(
    dir: &std::path::Path,
    result: rigzen_core::qc::wire::StudyResult,
    output: Option<PathBuf>,
) -> Result<serde_json::Value> {
    ensure!(
        archive::member(dir, "result.json")?
            == serde_json::to_vec_pretty(&result.report["receipt"])?,
        "model receipt and observations disagree"
    );
    if let Some(path) = output {
        crate::write_new(&path, result.defaults_yaml.as_bytes())?;
    }
    Ok(result.report)
}

impl Study {
    pub fn run(self) -> Result<()> {
        let plan = self
            .input
            .open()?
            .qc_plan(
                archive::checked(&self.before)?.qc()?,
                archive::checked(&self.check)?.qc()?,
                self.position,
                Some(&self.name),
            )?
            .model_study(
                archive::checked(&self.vacant)?.vacant()?,
                match self.layout {
                    Layout::SingleRow => StudyLayout::SingleRow,
                    Layout::LinkedSerial => StudyLayout::LinkedSerial,
                },
            )?;
        let result = if let Some(dir) = self.verify {
            let id = self.build_id.as_deref().context("missing study ID")?;
            let independent =
                archive::checked(&self.independent.context("missing independent read")?)?
                    .vacant()?;
            let result = plan.verify(
                id,
                &archive::member(&dir, "build.json")?,
                |i| observation(&dir, i),
                independent,
            )?;
            finish(&dir, result, self.defaults_out)?
        } else if self.execute {
            ensure!(self.muted, "mute monitoring first");
            live::build_working(
                plan.authorize(self.build_id.as_deref().context("missing study ID")?)?,
                &self.out.context("missing study journal directory")?,
            )?
        } else {
            ensure!(
                self.build_id.is_none(),
                "use --build-id with --execute or --verify"
            );
            plan.review().clone()
        };
        println!("{}", serde_json::to_string_pretty(&result)?);
        Ok(())
    }
}
