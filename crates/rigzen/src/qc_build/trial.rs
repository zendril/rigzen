//! An unsaved trial has no CREATE, recall, H90 write or rollback path.
//! Reconstruct every phase from checked inputs. Never execute a log.
use super::*;
use crate::Device;
use rigzen_core::{
    capture::SelectionPlan,
    qc::wire::{StudyResult, VacantGrid},
    source::QcPlan,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Args)]
pub struct Trial {
    #[command(flatten)]
    inputs: QcInputs,
    /// Opt in to the source's preset-load message for this verified H90 program.
    #[arg(long,requires="installed_playlist",value_parser=clap::value_parser!(u8).range(1..=99))]
    program: Option<u8>,
    /// Explicitly use the supported QC-only serial stage and final stored ports.
    #[arg(long,conflicts_with_all=["program","installed_playlist"])]
    stored_ports: bool,
    /// Perform this exact trial once. Leaves the last working grid unsaved.
    #[arg(long,requires_all=["trial_id","muted","out"],conflicts_with_all=["verify","audit"])]
    execute: bool,
    /// Confirm external monitoring is muted throughout the trial.
    #[arg(long, requires = "execute")]
    muted: bool,
    /// Exact trial ID from the offline preview.
    #[arg(long, conflicts_with = "audit")]
    trial_id: Option<String>,
    /// New private folder for the journal and independently checked defaults.
    #[arg(long, requires = "execute")]
    out: Option<PathBuf>,
    /// Recompute and compare the recorded trial offline.
    #[arg(long, requires = "trial_id", conflicts_with = "audit")]
    verify: Option<PathBuf>,
    /// Audit separate, completed phase journals offline. No trial ID required.
    #[arg(long)]
    audit: Option<PathBuf>,
}

fn compare(dir: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    ensure!(
        archive::member(dir, name)? == bytes,
        "trial {name} differs from the recomputed content"
    );
    Ok(())
}

fn exact_members<'a>(dir: &Path, names: impl IntoIterator<Item = &'a str>) -> Result<()> {
    ensure!(
        members(dir)?
            == names
                .into_iter()
                .map(str::to_owned)
                .collect::<BTreeSet<_>>(),
        "missing or unexpected QC trial journal entries"
    );
    Ok(())
}

fn advance(plan: WorkingPlan, folder: &Path) -> Result<WorkingPlan> {
    let count = inspect_steps(folder, false, true)?;
    ensure!(
        count > 0 && plan.review()["request_count"] == count,
        "unexpected number of QC trial steps"
    );
    plan.replay_completed(
        &archive::member(folder, "build.json")?,
        &archive::member(folder, "result.json")?,
        |n| observation(folder, n),
    )
}

fn next(plan: WorkingPlan, program: Option<u8>) -> Result<Option<(&'static str, WorkingPlan)>> {
    match plan.review()["phase"].as_str() {
        Some("routing") => Ok(Some(("build-routing", plan))),
        Some("models") => Ok(Some(("build-models", plan))),
        Some("settings") => Ok(Some(("build-settings", plan))),
        Some("stored_ports") => Ok(Some(("build-ports", plan))),
        Some("inspect") if plan.review()["midi_matches"] == true => Ok(None),
        Some("inspect") => Ok(Some((
            "on-load",
            plan.on_load(program.context("unreviewed MIDI change")?)?,
        ))),
        _ => anyhow::bail!("unexpected QC trial phase"),
    }
}

impl Trial {
    pub fn run(self) -> Result<()> {
        let qc = self.inputs.plan()?;
        let selection = self.inputs.selection()?;
        let review = qc.trial_sequence(&selection, self.program, self.stored_ports)?;
        let Some(dir) = self
            .out
            .as_deref()
            .or(self.verify.as_deref())
            .or(self.audit.as_deref())
        else {
            ensure!(
                !self.execute && self.trial_id.is_none(),
                "use --trial-id with --execute or --verify"
            );
            println!("{}", serde_json::to_string_pretty(&review)?);
            return Ok(());
        };
        if self.audit.is_none() {
            ensure!(
                review["trial_id"] == self.trial_id.as_deref().context("missing trial ID")?,
                "stale QC trial review"
            );
            let bytes = serde_json::to_vec_pretty(&review)?;
            if self.execute {
                ensure!(self.muted, "mute external monitoring before a QC trial");
                crate::stage::create(dir)?;
                crate::write_new(&dir.join("trial.json"), &bytes)?;
            }
            compare(dir, "trial.json", &bytes)?;
        }
        let result=self.perform(qc,selection,dir,&review).context(
            "QC trial incomplete. Preserve the journals, check the current state and do not repeat a device action")?;
        println!("{}", serde_json::to_string_pretty(&result)?);
        Ok(())
    }

    fn start(&self, qc: QcPlan, blank: VacantGrid) -> Result<WorkingPlan> {
        if self.stored_ports {
            qc.stored_ports(blank)
        } else {
            qc.working(blank)
        }
    }

    fn bound(&self, review: &Value) -> Result<QcPlan> {
        let qc = self.inputs.plan()?;
        ensure!(
            qc.report()["plan_id"] == review["installation_plan_id"],
            "QC trial source, destination or evidence changed"
        );
        Ok(qc)
    }

    // Regenerate the plan after each live phase. Verify the selection and
    // all preceding requests before deriving the next permit.
    fn restore(&self, dir: &Path, review: &Value, completed: &[&str]) -> Result<WorkingPlan> {
        let (blank, _) =
            install::select_blank(&self.inputs, false, self.inputs.selection()?, dir, review)?;
        let mut plan = self.start(self.bound(review)?, blank)?;
        for &name in completed {
            let (step, prepared) =
                next(plan, self.program)?.context("unexpected phase after completed trial")?;
            ensure!(step == name, "QC trial order changed");
            plan = advance(prepared, &dir.join(name))?;
        }
        Ok(plan)
    }

    // The first preflight after insertion is an independent observation
    // of the defaults. A grid after settings cannot fill this role.
    fn defaults(&self, dir: &Path, review: &Value, completed: &[&str]) -> Result<StudyResult> {
        let i = completed
            .iter()
            .position(|s| *s == "build-models")
            .context("missing verified model insertion")?;
        let plan = self.restore(dir, review, &completed[..i])?;
        let id = plan.review()["build_id"]
            .as_str()
            .context("missing model build ID")?
            .to_owned();
        let after = if let Some(next) = completed.get(i + 1) {
            observation(&dir.join(next), 0)?
        } else {
            archive::checked(&dir.join("qc-after"))?.vacant()?
        };
        let folder = dir.join("build-models");
        let result = plan.inspect_models(
            &id,
            &archive::member(&folder, "build.json")?,
            |i| observation(&folder, i),
            after,
        )?;
        compare(
            &folder,
            "result.json",
            &serde_json::to_vec_pretty(&result.report["receipt"])?,
        )?;
        Ok(result)
    }

    fn pedal(&self, dir: &Path, name: &str, review: &Value) -> Result<Value> {
        if self.program.is_none() {
            return Ok(Value::Null);
        }
        let file = dir.join(name);
        if self.execute {
            live::read(Device::H90, Some(&file), true, true, None)?;
        }
        let saved = self.inputs.installed()?;
        self.bound(review)?
            .check_install_playlist(&saved, &archive::checked(&file)?.installation_playlist()?)
    }

    fn observed(&self, dir: &Path, name: &str) -> Result<VacantGrid> {
        let file = dir.join(name);
        if self.execute {
            live::read(
                Device::Qc,
                Some(&file),
                false,
                true,
                Some(self.inputs.position),
            )?;
        }
        archive::checked(&file)?.vacant()
    }

    fn perform(
        &self,
        qc: QcPlan,
        selection: SelectionPlan,
        dir: &Path,
        review: &Value,
    ) -> Result<Value> {
        let first_pedal = self.pedal(dir, "h90-before", review)?;
        let (blank, checked) =
            install::select_blank(&self.inputs, self.execute, selection, dir, review)?;
        let switch = dir.join("switch");
        exact_members(
            &switch,
            [
                "selection.json",
                "before",
                "intent.json",
                "after",
                "result.json",
            ],
        )?;
        compare(
            &switch,
            "result.json",
            &serde_json::to_vec_pretty(&checked)?,
        )?;
        let mut working = self.start(qc, blank)?;
        let mut completed = vec![];
        let mut phases = vec![];
        let mut total = 0;
        while working.review()["phase"] != "inspect" || working.review()["midi_matches"] != true {
            let (step, prepared) = next(working, self.program)?.context("incomplete QC trial")?;
            ensure!(
                !completed.contains(&step) && completed.len() < 4,
                "QC trial failed to advance"
            );
            let phase = prepared.review();
            let id = phase["build_id"]
                .as_str()
                .context("missing trial build ID")?
                .to_owned();
            let count = phase["request_count"]
                .as_u64()
                .context("missing QC request count")?;
            ensure!(
                (1..=998).contains(&count),
                "trial exceeds the checked phase journal capacity"
            );
            phases.push(json!({"phase":phase["phase"],"requests":count,"build_id":id}));
            completed.push(step);
            total += count;
            let folder = dir.join(step);
            working = if self.execute {
                live::build_working(prepared.authorize(&id)?, &folder)?;
                self.restore(dir, review, &completed)?
            } else {
                advance(prepared, &folder)?
            };
        }
        ensure!(
            completed.contains(&"on-load") == self.program.is_some()
                && completed.contains(&"build-ports") == self.stored_ports,
            "missing or unexpected MIDI or port phase"
        );
        let after = self.observed(dir, "qc-after")?;
        let final_pedal = self.pedal(dir, "h90-after", review)?;
        ensure!(
            first_pedal == final_pedal,
            "H90 selection, settings or saved files changed during trial"
        );
        let check = self.observed(dir, "qc-check")?;
        let observed = working.check_trial(&after, &check)?;
        let defaults = self.defaults(dir, review, &completed)?;
        let mut names = completed;
        names.extend(["switch", "qc-after", "qc-check"]);
        if self.program.is_some() {
            names.extend(["h90-before", "h90-after"]);
        }
        let mut result = json!({"format":"rigzen.qc-trial-result","version":1,
            "trial_id":review["trial_id"],"separate_phase_audit":self.audit.is_some(),
            "phases":phases,"working_requests_verified":total,"inspection":observed,
            "h90":final_pedal,"insertion_readbacks":defaults.report["insertion_readbacks"],
            "defaults_definition_sha256":defaults.report["defaults_definition_sha256"],
            "independent_defaults_match":true,"writes_h90":false,"direct_program_change":false,
            "saved":false,"recall_verified":false,"audio_verified":false,"device_write_allowed":false});
        if self.audit.is_none() {
            let yaml = defaults.defaults_yaml.as_bytes();
            let receipt = serde_json::to_vec_pretty(&result)?;
            if self.execute {
                crate::write_new(&dir.join("defaults.yaml"), yaml)?;
                crate::write_new(&dir.join("result.json"), &receipt)?;
            }
            compare(dir, "defaults.yaml", yaml)?;
            compare(dir, "result.json", &receipt)?;
            names.extend(["trial.json", "defaults.yaml", "result.json"]);
        }
        exact_members(dir, names)?;
        result["offline_only"] = json!(!self.execute);
        Ok(result)
    }
}
