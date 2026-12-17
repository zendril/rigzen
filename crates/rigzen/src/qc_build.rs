//! Explicit, standalone working-grid construction. Startup, preview and
//! previous-run verification do not open either device.
mod finish;
mod install;
use crate::{archive, live, source::install::QcInputs};
use anyhow::{Context, Result, ensure};
use clap::Args;
pub use finish::Finish;
pub use install::Install;
use rigzen_core::qc::wire::WorkingPlan;
use std::path::{Path, PathBuf};

#[derive(Args)]
struct History {
    #[command(flatten)]
    inputs: QcInputs,
    /// Original selected, clean, unnamed working observation.
    #[arg(long)]
    vacant: PathBuf,
    /// Recheck every observation of a prior completed phase. Repeat in order.
    #[arg(long)]
    previous: Vec<PathBuf>,
}

#[derive(Args)]
pub struct Build {
    #[command(flatten)]
    history: History,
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

impl History {
    fn complete(self) -> Result<WorkingPlan> {
        let initial = archive::checked(&self.vacant)?.vacant()?;
        let mut plan = self.inputs.plan()?.working(initial)?;
        for dir in self.previous {
            plan = replay(plan, &dir)?;
        }
        Ok(plan)
    }
}

fn replay(plan: WorkingPlan, dir: &Path) -> Result<WorkingPlan> {
    let record = archive::member(dir, "build.json")?;
    plan.replay(&record, |n| {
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
    })
}

#[derive(Args)]
pub struct OnLoad {
    #[command(flatten)]
    history: History,
    /// H90 playlist position, 1 to 99. Must match the verified load role.
    #[arg(long,value_parser=clap::value_parser!(u8).range(1..=99))]
    program: u8,
    /// Send only the reviewed QC load setting. Never sends a live PC.
    #[arg(long,requires_all=["build_id","out"],conflicts_with="verify")]
    execute: bool,
    /// Exact load review ID, distinct from any construction phase ID.
    #[arg(long)]
    build_id: Option<String>,
    /// New private folder to record the preflight, intent and result.
    #[arg(long, requires = "execute")]
    out: Option<PathBuf>,
    /// Recheck a recorded load-setting run offline.
    #[arg(long, requires = "build_id")]
    verify: Option<PathBuf>,
}

impl OnLoad {
    pub fn run(self) -> Result<()> {
        let plan = self.history.complete()?.on_load(self.program)?;
        let result = if let Some(dir) = self.verify {
            ensure!(
                plan.review()["build_id"]
                    == self.build_id.as_deref().context("missing load review ID")?,
                "stale QC load review"
            );
            let finished = replay(plan, &dir)?;
            let review = finished.review();
            ensure!(
                review["phase"] == "inspect"
                    && review["midi_matches"] == true
                    && review["settings_match_except_name_and_midi"] == true,
                "pending QC settings after load edit"
            );
            serde_json::json!({"format":"rigzen.qc-on-load-verification","version":1,
                "offline_only":true,"working_settings_match":true,"midi_matches":true,
                "destination":review["destination"],"active_scene":review["active_scene"],
                "dirty":review["dirty"],"working_sha256":review["current_grid_sha256"],
                "build_id":self.build_id,"program":self.program,
                "observed_on_load":finished.observed_load()?,"directory_unchanged":true,
                "name_pending_create":true,"saved":false,"physical_recall_verified":false})
        } else if self.execute {
            let permit =
                plan.authorize(self.build_id.as_deref().context("missing load review ID")?)?;
            live::build_working(
                permit,
                self.out
                    .as_deref()
                    .context("missing QC load run directory")?,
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

impl Build {
    pub fn run(self) -> Result<()> {
        let plan = self.history.complete()?;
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
