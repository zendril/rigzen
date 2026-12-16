//! Explicit, standalone working-grid construction. Startup, preview and
//! previous-run verification do not open either device.
use crate::{archive, live, source::install::QcInputs};
use anyhow::{Context, Result, ensure};
use clap::Args;
use std::path::PathBuf;

#[derive(Args)]
pub struct Build {
    #[command(flatten)]
    inputs: QcInputs,
    /// Original selected, clean, unnamed working observation.
    #[arg(long)]
    vacant: PathBuf,
    /// Recheck every observation of a prior completed phase. Repeat in order.
    #[arg(long)]
    previous: Vec<PathBuf>,
    /// Apply only this reviewed phase to the matching unsaved grid.
    #[arg(long,requires_all=["build_id","muted","out"])]
    execute: bool,
    /// Exact build ID printed by this phase's offline preview.
    #[arg(long, requires = "execute")]
    build_id: Option<String>,
    /// Confirm external audio monitoring is muted for construction.
    #[arg(long, requires = "execute")]
    muted: bool,
    /// New private folder for the preflight, intents and all observations.
    #[arg(long, requires = "execute")]
    out: Option<PathBuf>,
}

impl Build {
    pub fn run(self) -> Result<()> {
        let initial = archive::checked(&self.vacant)?.vacant()?;
        let mut plan = self.inputs.plan()?.working(initial)?;
        for dir in self.previous {
            let record = archive::member(&dir, "build.json")?;
            plan = plan.replay(&record, |n| {
                let path = if n == 0 {
                    dir.join("before")
                } else {
                    let step = dir.join(format!("step-{n:03}"));
                    ensure!(
                        archive::member(&step, "intent.json")?
                            == br#"{"delivery":"unknown","automatic_retry":false}"#,
                        "invalid QC build intent"
                    );
                    step.join("after")
                };
                archive::checked(&path)?.vacant()
            })?;
        }
        let result = if self.execute {
            ensure!(self.muted, "mute monitoring before applying this phase");
            let permit =
                plan.authorize(self.build_id.as_deref().context("missing QC build ID")?)?;
            live::build_working(
                permit,
                self.out
                    .as_deref()
                    .context("missing QC build run directory")?,
            )?
        } else {
            plan.review().clone()
        };
        println!("{}", serde_json::to_string_pretty(&result)?);
        Ok(())
    }
}
