//! Explicit standalone reference port study. The ordinary build and
//! installation commands cannot chain this operation or save its output.
use super::{BypassEvidence, History, archive, live, observation};
use anyhow::{Context, Result, ensure};
use clap::Args;
use std::path::PathBuf;

#[derive(Args)]
pub struct Ports {
    #[command(flatten)]
    history: History,
    #[command(flatten)]
    bypass: BypassEvidence,
    /// Independent observation of the completed unsaved serial build.
    #[arg(long)]
    trial: PathBuf,
    /// Apply just the reviewed port changes. Never saves.
    #[arg(long, requires_all=["build_id","muted","out"], conflicts_with="verify")]
    execute: bool,
    /// Exact ID of this port review.
    #[arg(long)]
    build_id: Option<String>,
    /// Confirm monitoring is muted.
    #[arg(long, requires = "execute")]
    muted: bool,
    /// New private directory for every request and observation.
    #[arg(long, requires = "execute")]
    out: Option<PathBuf>,
    /// Verify a complete port study journal offline.
    #[arg(long,requires_all=["independent","build_id"])]
    verify: Option<PathBuf>,
    /// Independent observation after the last port change.
    #[arg(long, requires = "verify")]
    independent: Option<PathBuf>,
    /// Write the verified trial to a new standalone definition offline.
    #[arg(long, requires = "verify")]
    observed_out: Option<PathBuf>,
}

impl Ports {
    pub fn run(self) -> Result<()> {
        let plan = self
            .history
            .with_bypass(self.bypass)?
            .port_study(archive::checked(&self.trial)?.vacant()?)?;
        let result = if let Some(dir) = self.verify {
            let id = self.build_id.as_deref().context("missing port review ID")?;
            let independent =
                archive::checked(&self.independent.context("missing independent port read")?)?
                    .vacant()?;
            let checked = plan.verify(
                id,
                &archive::member(&dir, "build.json")?,
                |n| observation(&dir, n),
                independent,
            )?;
            ensure!(
                archive::member(&dir, "result.json")?
                    == serde_json::to_vec_pretty(&checked.report["receipt"])?,
                "port study receipt differs from observations"
            );
            if let Some(path) = self.observed_out {
                crate::write_new(&path, checked.observed_yaml.as_bytes())?;
            }
            checked.report
        } else if self.execute {
            ensure!(self.muted, "mute monitoring before changing QC ports");
            live::build_working(
                plan.authorize(self.build_id.as_deref().context("missing port review ID")?)?,
                &self.out.context("missing port study directory")?,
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
