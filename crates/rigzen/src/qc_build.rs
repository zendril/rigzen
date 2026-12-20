//! Explicit, standalone working-grid construction. Startup, preview and
//! previous-run verification do not open either device.
mod finish;
mod install;
mod ports;
mod study;
mod trial;
use crate::{archive, live, source::install::QcInputs};
use anyhow::{Context, Result, ensure};
use clap::Args;
pub use finish::Finish;
pub(crate) use finish::finish_tone;
pub use install::Install;
pub use ports::Ports;
use rigzen_core::qc::wire::WorkingPlan;
use std::path::{Path, PathBuf};
pub use study::Study;
pub use trial::Trial;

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
    /// Independent vacant-position read after a partially completed model phase.
    /// Use only with a contiguous series of verified insertion readbacks.
    #[arg(long, requires = "previous")]
    placement_check: Option<PathBuf>,
    /// Independent read when the final primary assignment also created
    /// the latch originally planned as a separate, unattempted update.
    #[arg(long, requires = "previous")]
    latch_check: Option<PathBuf>,
}

#[derive(Args, Default)]
struct BypassEvidence {
    /// First independent observation after a final unconfirmed Scene A bypass intent.
    #[arg(long,requires_all=["previous","bypass_check"], conflicts_with="latch_check")]
    bypass_readback: Option<PathBuf>,
    /// Second, later matching observation. Neither read can replace an earlier step.
    #[arg(long, requires = "bypass_readback")]
    bypass_check: Option<PathBuf>,
}

#[derive(Args)]
pub struct Build {
    #[command(flatten)]
    bypass: BypassEvidence,
    #[command(flatten)]
    history: History,
    /// Rebuild a supported QC-only stored-port trial via a serial stage. No save or MIDI.
    #[arg(long, conflicts_with = "inspect_models")]
    stored_ports: bool,
    /// Apply only this reviewed phase to the matching unsaved grid.
    #[arg(long,requires_all=["build_id","muted","out"])]
    execute: bool,
    /// Exact build ID printed by this phase's offline preview.
    #[arg(long)]
    build_id: Option<String>,
    /// Recover model defaults from a completed insertion journal offline.
    #[arg(long,requires_all=["build_id","independent"],conflicts_with="execute")]
    inspect_models: Option<PathBuf>,
    /// Separate matching observation after insertion, before any settings.
    #[arg(long, requires = "inspect_models")]
    independent: Option<PathBuf>,
    /// Write the independently verified defaults to a new YAML file.
    #[arg(long, requires = "inspect_models")]
    defaults_out: Option<PathBuf>,
    /// Confirm external audio monitoring is muted for construction.
    #[arg(long, requires = "execute")]
    muted: bool,
    /// New private folder for the preflight, intents and all observations.
    #[arg(long, requires = "execute")]
    out: Option<PathBuf>,
}

impl History {
    fn complete(self) -> Result<WorkingPlan> {
        self.with_bypass(BypassEvidence::default())
    }
    fn with_bypass(self, bypass: BypassEvidence) -> Result<WorkingPlan> {
        self.review(bypass, false)
    }
    fn review(self, bypass: BypassEvidence, stored_ports: bool) -> Result<WorkingPlan> {
        let mut interrupted = bypass.bypass_readback.zip(bypass.bypass_check);
        let initial = archive::checked(&self.vacant)?.vacant()?;
        let inputs = self.inputs.plan()?;
        let mut plan = if stored_ports {
            inputs.stored_ports(initial)?
        } else {
            inputs.working(initial)?
        };
        let mut check = self.placement_check;
        let mut latch = self.latch_check;
        for dir in self.previous {
            if plan.review()["phase"] == "models"
                && let Some(path) = check.take()
            {
                let seen = observed_count(&dir, false)?;
                let record = archive::member(&dir, "build.json")?;
                let fresh = archive::checked(&path)?.vacant()?;
                plan = plan.continue_placement(&record, seen, |i| observation(&dir, i), fresh)?;
            } else if plan.review()["phase"] == "settings"
                && let Some((after, check)) = interrupted.take()
            {
                let attempted = observed_count(&dir, true)?;
                let record = archive::member(&dir, "build.json")?;
                plan = plan.continue_bypass(
                    &record,
                    attempted,
                    |i| observation(&dir, i),
                    archive::checked(&after)?.vacant()?,
                    archive::checked(&check)?.vacant()?,
                )?;
            } else if plan.review()["phase"] == "settings"
                && let Some(path) = latch.take()
            {
                let seen = observed_count(&dir, false)?;
                let record = archive::member(&dir, "build.json")?;
                let fresh = archive::checked(&path)?.vacant()?;
                plan =
                    plan.verify_automatic_latch(&record, seen, |i| observation(&dir, i), fresh)?;
            } else {
                plan = replay(plan, &dir)?;
            }
        }
        ensure!(
            interrupted.is_none(),
            "no matching settings phase for the bypass evidence"
        );
        ensure!(
            check.is_none(),
            "no matching prior model phase for the independent check"
        );
        ensure!(
            latch.is_none(),
            "no matching settings phase for the independent latch check"
        );
        Ok(plan)
    }
}

fn replay(plan: WorkingPlan, dir: &Path) -> Result<WorkingPlan> {
    let record = archive::member(dir, "build.json")?;
    plan.replay(&record, |n| observation(dir, n))
}

pub(crate) fn members(path: &Path) -> Result<std::collections::BTreeSet<String>> {
    bounded_members(path, 1001)
}

pub(crate) fn bounded_members(
    path: &Path,
    limit: usize,
) -> Result<std::collections::BTreeSet<String>> {
    use std::{collections::BTreeSet, fs};
    ensure!(
        fs::symlink_metadata(path)?.is_dir(),
        "expected a placement journal directory"
    );
    let mut result = BTreeSet::new();
    for member in fs::read_dir(path)? {
        let entry = member?;
        let ty = entry.file_type()?;
        ensure!(
            ty.is_dir() || ty.is_file(),
            "unexpected placement journal entry"
        );
        result.insert(
            entry
                .file_name()
                .into_string()
                .map_err(|_| anyhow::anyhow!("invalid placement journal name"))?,
        );
        ensure!(result.len() <= limit, "excess journal entries");
    }
    Ok(result)
}

fn observed_count(dir: &Path, final_intent: bool) -> Result<usize> {
    inspect_steps(dir, final_intent, false)
}

pub(crate) fn inspect_steps(dir: &Path, final_intent: bool, completed: bool) -> Result<usize> {
    use std::collections::BTreeSet;
    let mut items = members(dir)?;
    ensure!(
        items.remove("build.json") && items.remove("before"),
        "missing QC build preflight"
    );
    if completed {
        ensure!(
            items.remove("result.json"),
            "missing completed QC phase receipt"
        );
    }
    let count = items.len();
    for i in 1..=count {
        let name = format!("step-{i:03}");
        let step = dir.join(&name);
        let mut expected = BTreeSet::from(["intent.json".to_owned()]);
        if !final_intent || i != count {
            expected.insert("after".to_owned());
        }
        ensure!(
            items.remove(&name)
                && members(&step)? == expected
                && archive::member(&step, "intent.json")? == crate::DELIVERY_INTENT,
            "journal has missing readback, unconfirmed intent or unexpected files"
        );
    }
    Ok(count)
}

#[test]
fn interrupted_journal_accepts_only_the_expected_last_intent() -> Result<()> {
    use std::fs;
    let dir = std::env::temp_dir().join(format!(
        "rigzen-phase-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    fs::create_dir(&dir)?;
    fs::create_dir(dir.join("before"))?;
    fs::write(dir.join("build.json"), b"{}")?;
    let step = |i| dir.join(format!("step-{i:03}"));
    let append = |i| -> Result<()> {
        fs::create_dir(step(i))?;
        fs::write(step(i).join("intent.json"), crate::DELIVERY_INTENT)?;
        Ok(())
    };
    append(1)?;
    fs::create_dir(step(1).join("after"))?;
    assert_eq!(observed_count(&dir, false)?, 1);
    assert!(observed_count(&dir, true).is_err());
    assert!(inspect_steps(&dir, false, true).is_err());
    fs::write(dir.join("result.json"), b"{}")?;
    assert_eq!(inspect_steps(&dir, false, true)?, 1);
    assert!(observed_count(&dir, false).is_err());
    fs::remove_file(dir.join("result.json"))?;
    append(2)?;
    assert_eq!(observed_count(&dir, true)?, 2);
    assert!(observed_count(&dir, false).is_err());
    fs::write(step(2).join("intent.json"), b"{}")?;
    assert!(observed_count(&dir, true).is_err());
    fs::write(step(2).join("intent.json"), crate::DELIVERY_INTENT)?;
    append(3)?;
    assert!(observed_count(&dir, true).is_err());
    fs::remove_dir_all(dir)?;
    Ok(())
}

pub(crate) fn observation(dir: &Path, n: usize) -> Result<rigzen_core::qc::wire::VacantGrid> {
    let path = if n == 0 {
        dir.join("before")
    } else {
        let step = dir.join(format!("step-{n:03}"));
        ensure!(
            archive::member(&step, "intent.json")? == crate::DELIVERY_INTENT,
            "invalid QC build intent"
        );
        step.join("after")
    };
    archive::checked(&path)?.vacant()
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
        let plan = self.history.review(self.bypass, self.stored_ports)?;
        let result = if let Some(dir) = self.inspect_models {
            let independent =
                archive::checked(&self.independent.context("missing independent read")?)?
                    .vacant()?;
            let checked = plan.inspect_models(
                self.build_id.as_deref().context("missing model ID")?,
                &archive::member(&dir, "build.json")?,
                |i| observation(&dir, i),
                independent,
            )?;
            study::finish(&dir, checked, self.defaults_out)?
        } else if self.execute {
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
            ensure!(
                self.build_id.is_none(),
                "use --build-id with --execute or --inspect-models"
            );
            plan.review().clone()
        };
        println!("{}", serde_json::to_string_pretty(&result)?);
        Ok(())
    }
}
