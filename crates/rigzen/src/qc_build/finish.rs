//! One review and one result for a complete QC save and optional paired
//! recall. Each mutation still uses its own verified, non-reusable journal.
use super::*;
use crate::Device;
use rigzen_core::{
    capture::Qc,
    h90::install::Playlist,
    qc::wire::{CreatedGrid, SavePermit, SavePlan},
};
use serde_json::{Value, json};

#[derive(Args)]
pub struct Finish {
    #[command(flatten)]
    history: History,
    /// Recheck a completed qc-on-load run before saving a paired build.
    #[arg(long, requires = "program")]
    load_run: Option<PathBuf>,
    /// Verified on-load H90 playlist number. Never sent directly to the H90.
    #[arg(long,requires="load_run",value_parser=clap::value_parser!(u8).range(1..=99))]
    program: Option<u8>,
    /// After saving, recall this original zero-based QC position and return.
    /// Both presets must select distinct known H90 programs. Reads the H90.
    #[arg(long, requires = "load_run")]
    via: Option<u8>,
    /// Recover a prior CREATE with no attempted switch. Disables saving.
    #[arg(long,requires_all=["via","created"])]
    recall_only: Option<PathBuf>,
    /// Diagnostic post-creation archive taken independently.
    #[arg(long, requires = "recall_only")]
    created: Option<PathBuf>,
    /// Execute the exact reviewed operations. Only switch with --via.
    #[arg(long,requires_all=["save_id","out"],conflicts_with="verify")]
    execute: bool,
    /// Exact ID from the full save and optional round-trip preview.
    #[arg(long)]
    save_id: Option<String>,
    /// New private journal directory. An existing run cannot be resumed.
    #[arg(long, requires = "execute")]
    out: Option<PathBuf>,
    /// Verify run evidence offline. Does not use the saved result as input.
    #[arg(long, requires = "save_id")]
    verify: Option<PathBuf>,
}

impl Finish {
    pub fn run(self) -> Result<()> {
        let saved = if self.via.is_some() {
            Some(self.history.inputs.installed()?)
        } else {
            None
        };
        let mut built = self.history.complete()?;
        if let Some(dir) = self.load_run {
            built = replay(
                built.on_load(self.program.context("missing program")?)?,
                &dir,
            )?;
        }
        let plan = built.save(self.via)?;
        let prior = self.recall_only.as_deref().zip(self.created.as_deref());
        let (review, recovered) = review_finish(&plan, prior, self.verify.is_some())?;
        if !self.execute && self.verify.is_none() {
            ensure!(
                self.save_id.is_none(),
                "use --save-id with --execute or --verify"
            );
            println!("{}", serde_json::to_string_pretty(&review)?);
            return Ok(());
        }
        ensure!(
            review["save_id"] == self.save_id.as_deref().context("missing save ID")?,
            "stale QC finish review"
        );
        let dir = self
            .out
            .as_deref()
            .or(self.verify.as_deref())
            .context("missing run directory")?;
        let result = run_finish(
            &plan,
            saved.as_ref(),
            dir,
            self.execute,
            review,
            recovered,
            None,
        )?;
        println!("{}", serde_json::to_string_pretty(&result)?);
        Ok(())
    }
}

fn review_finish(
    plan: &SavePlan,
    prior: Option<(&Path, &Path)>,
    verifying: bool,
) -> Result<(Value, Option<Recovery>)> {
    let original = plan.review()["save_id"]
        .as_str()
        .context("missing original save ID")?;
    let permit = plan.authorize(original)?;
    let recovered = match prior {
        Some((run, sample)) => {
            ensure!(
                archive::member(run, "finish.json")? == plan.record()?
                    && !run.join("away").try_exists()?
                    && !run.join("return").try_exists()?,
                "mismatched creation review or prior selection attempt"
            );
            let dir = run.join("create");
            intent(&dir)?;
            let before = archive::checked(&dir.join("before"))?.vacant()?;
            let after = archive::checked(sample)?.created()?;
            let creation = permit.verify(&before, &after)?;
            permit.leave(&after)?;
            let claim = run.join("recall-only.json");
            if !verifying {
                ensure!(!claim.try_exists()?, "a recall-only run already started");
            }
            Some(Recovery {
                creation,
                after,
                claim,
            })
        }
        None => None,
    };
    let mut review = plan.review().clone();
    if let Some(r) = &recovered {
        review["format"] = "rigzen.qc-recall-only-plan".into();
        review["original_save_id"] = original.into();
        review["create_count"] = 0.into();
        review["dirty"] = false.into();
        review["working_sha256"] = r.creation["working_sha256"].clone();
        review["observation_sha256"] =
            rigzen_core::digest(&serde_json::to_vec(&r.after.report(true)?)?).into();
        review["creation"] = r.creation.clone();
        review["save_id"] = rigzen_core::digest(&serde_json::to_vec(&review)?).into();
    }
    Ok((review, recovered))
}

/// The caller has checked the complete sequence ID, including the name,
/// both positions and both load events. Never infer recovery during execution.
pub(super) fn complete(
    plan: &SavePlan,
    saved: &Playlist,
    root: &Path,
    execute: bool,
    allow_prior: bool,
    active: Option<&str>,
) -> Result<Value> {
    let original = root.join("finish");
    let sample = root.join("post-create");
    let paired = root.join("paired");
    let recover = allow_prior && !execute && paired.try_exists()?;
    let prior = recover.then_some((original.as_path(), sample.as_path()));
    let (review, recovered) = review_finish(plan, prior, !execute)?;
    let dir = if recover { &paired } else { &original };
    run_finish(plan, Some(saved), dir, execute, review, recovered, active)
}

/// A separate explicit save review, bound to the final definition and
/// selection. A tone can never fall through to a paired installer.
pub(crate) fn finish_tone(plan: &SavePlan, id: &str, dir: &Path, execute: bool) -> Result<Value> {
    plan.authorize(id)?;
    ensure!(
        plan.review()["qc_only_recall"] == true && plan.review()["reads_h90"] == false,
        "expected a reviewed QC-only save and recall"
    );
    run_finish(plan, None, dir, execute, plan.review().clone(), None, None)
}

fn run_finish(
    plan: &SavePlan,
    saved: Option<&Playlist>,
    dir: &Path,
    execute: bool,
    review: Value,
    recovered: Option<Recovery>,
    active: Option<&str>,
) -> Result<Value> {
    let permit = plan.authorize(
        plan.review()["save_id"]
            .as_str()
            .context("missing save ID")?,
    )?;
    let record = serde_json::to_vec_pretty(&review)?;
    if execute {
        crate::stage::create(dir)?;
        crate::write_new(&dir.join("finish.json"), &record)?;
    }
    ensure!(
        archive::member(dir, "finish.json")? == record,
        "QC finish review changed"
    );
    if let Some(r) = &recovered {
        if execute {
            crate::write_new(&r.claim, &record)?;
        }
        ensure!(
            crate::read(&r.claim)? == record,
            "unexpected recovery record"
        );
    }
    let run = Run {
        dir,
        live: execute,
        plan,
        permit,
    };
    let report = run.perform(saved,recovered,active).context(
            "QC finish incomplete. Inspect recorded observations and device state. Never repeat a possible save or selection")?;
    if execute {
        let result = serde_json::to_string_pretty(&report)?;
        crate::write_new(&dir.join("result.json"), result.as_bytes()).context(
            "verified observations but could not write the receipt. Use --verify, do not resend",
        )?;
    }
    Ok(report)
}

struct Recovery {
    creation: Value,
    after: CreatedGrid,
    claim: PathBuf,
}

struct Run<'a> {
    dir: &'a Path,
    live: bool,
    plan: &'a SavePlan,
    permit: SavePermit<'a>,
}

pub(super) fn intent(dir: &Path) -> Result<()> {
    ensure!(
        archive::member(dir, "intent.json")?
            == br#"{"delivery":"unknown","automatic_retry":false}"#,
        "missing or invalid operation intent"
    );
    Ok(())
}

impl Run<'_> {
    fn h90(&self, name: &str, saved: &Playlist, returning: Option<bool>) -> Result<Value> {
        let dir = self.dir.join(name);
        if self.live {
            live::read(Device::H90, Some(&dir), true, true, None)?;
        }
        let observed = archive::checked(&dir)?.installation_playlist()?;
        let slot = returning
            .map(|v| self.plan.expected_program(v))
            .transpose()?;
        self.plan.check_playlist(saved, &observed, slot)
    }

    fn leave(&self, after: &CreatedGrid) -> Result<Qc> {
        let dir = self.dir.join("away");
        let permit = self.permit.leave(after)?;
        if self.live {
            live::leave(&permit, &dir)?;
        }
        ensure!(
            archive::member(&dir, "selection.json")? == permit.record()?,
            "outbound review changed"
        );
        intent(&dir)?;
        let source = archive::checked(&dir.join("before"))?.created()?;
        let reached = archive::checked(&dir.join("after"))?.qc()?;
        permit.verify(&source, &reached)?;
        Ok(reached)
    }
    fn return_to_preset(&self, after: &CreatedGrid, away: &Qc) -> Result<Qc> {
        let name = "return";
        let dir = self.dir.join(name);
        let check = self.dir.join(format!("{name}-check"));
        if self.live {
            live::read(Device::Qc, Some(&check), false, true, None)?;
        }
        let permit = self
            .permit
            .return_selection(after, away, archive::checked(&check)?.qc()?)?;
        let record = permit.record()?;
        if self.live {
            live::select(permit, &dir)?;
        }
        ensure!(
            archive::member(&dir, "selection.json")? == record,
            "QC selection review changed"
        );
        intent(&dir)?;
        let source = archive::checked(&dir.join("before"))?.qc()?;
        let reached = archive::checked(&dir.join("after"))?.qc()?;
        let verify = self
            .permit
            .return_selection(after, away, archive::checked(&check)?.qc()?)?;
        ensure!(
            verify.record()? == record,
            "QC check changed during selection"
        );
        verify.verify_named(&source, &reached)?;
        Ok(reached)
    }

    fn perform(
        &self,
        saved: Option<&Playlist>,
        recovered: Option<Recovery>,
        active: Option<&str>,
    ) -> Result<Value> {
        let start = saved
            .map(|p| self.h90("h90-start", p, None))
            .transpose()
            .context("H90 preflight failed before creating the QC preset")?;
        if let Some(id) = active {
            ensure!(
                start
                    .as_ref()
                    .is_some_and(|check| check["observation_sha256"] == id),
                "H90 working selection changed during the QC build. Stop before CREATE"
            );
        }
        let recovery_only = recovered.is_some();
        let (creation, after) = if let Some(r) = recovered {
            (r.creation, r.after)
        } else {
            let dir = self.dir.join("create");
            if self.live {
                live::save(&self.permit, &dir)?;
            }
            intent(&dir)?;
            let before = archive::checked(&dir.join("before"))?.vacant()?;
            let after = archive::checked(&dir.join("after"))?.created()?;
            (self.permit.verify(&before, &after)?, after)
        };
        let mut report = json!({"format":"rigzen.qc-finish-result","version":1,
            "offline_only":!self.live,"creation":creation,"recall_only":recovery_only,"automatic_retry":false,
            "direct_program_change":false,"h90_written":false,"round_trip_checked":false,
            "independent_saved_bytes_verified":false,"audio_verified":false});
        if self.plan.review()["qc_only_recall"] == true {
            ensure!(
                saved.is_none(),
                "unexpected H90 evidence in a QC-only tone session"
            );
            let away = self.leave(&after).context("QC-only switch away")?;
            let back = self
                .return_to_preset(&after, &away)
                .context("QC-only return")?;
            report["qc"] = self.plan.verify_recall(&after, &away, &back)?;
            report["round_trip_checked"] = true.into();
        } else if let Some(playlist) = saved {
            let away = self.leave(&after).context("QC switch away")?;
            let other = self
                .h90("h90-away", playlist, Some(false))
                .context("alternate H90 program")?;
            let back = self.return_to_preset(&after, &away).context("QC return")?;
            let qc = self.plan.verify_recall(&after, &away, &back)?;
            let loaded = self
                .h90("h90-return", playlist, Some(true))
                .context("return H90 program")?;
            report["round_trip_checked"] = true.into();
            report["qc"] = qc;
            report["h90"] = json!({"before":start,"away":other,"returned":loaded,
                "distinct_expected_programs_observed":true,"saved_playlist_unchanged":true,
                "wire_event_recorded":false});
        }
        Ok(report)
    }
}
