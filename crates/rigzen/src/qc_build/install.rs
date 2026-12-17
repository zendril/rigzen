//! One reviewed QC installation. Only a verified clean blank can enter
//! the builder. Every subsequent phase is derived from actual observations.
//! No device operation reads command bytes or a destination from the log.
use super::*;
use crate::Device;
use rigzen_core::{capture::SelectionPlan, qc::wire::VacantGrid, source::QcPlan};
use serde_json::{Value, json};

#[derive(Args)]
pub struct Install {
    #[command(flatten)]
    inputs: QcInputs,
    /// Original named zero-based QC position for the test between save and return.
    #[arg(long)]
    via: u8,
    /// Target's on-load role in the installed H90 playlist, from 1 to 99.
    #[arg(long,value_parser=clap::value_parser!(u8).range(1..=99))]
    program: u8,
    /// Run the complete reviewed sequence. Can permanently create one preset.
    #[arg(long,requires_all=["install_id","muted","out"],conflicts_with_all=["verify","audit"])]
    execute: bool,
    /// Confirm external monitoring is muted throughout the installation.
    #[arg(long, requires = "execute")]
    muted: bool,
    /// Exact ID of the complete offline review.
    #[arg(long, conflicts_with = "audit")]
    install_id: Option<String>,
    /// New private directory for every step and the combined result.
    #[arg(long, requires = "execute")]
    out: Option<PathBuf>,
    /// Recompute a completed sequence offline from its observations.
    #[arg(long, requires = "install_id", conflicts_with = "audit")]
    verify: Option<PathBuf>,
    /// Check previously executed, separate phase journals offline.
    #[arg(long)]
    audit: Option<PathBuf>,
    /// Optional separate directory containing finish and recovery journals.
    #[arg(long, requires = "audit")]
    finish_root: Option<PathBuf>,
}

fn phase_name(plan: &WorkingPlan) -> Result<&'static str> {
    match plan.review()["phase"].as_str() {
        Some("routing") => Ok("build-routing"),
        Some("models") => Ok("build-models"),
        Some("settings") => Ok("build-settings"),
        Some("inspect") => Ok("on-load"),
        _ => anyhow::bail!("unrecognized QC build phase"),
    }
}
fn prepare(plan: WorkingPlan, step: &str, program: u8) -> Result<WorkingPlan> {
    ensure!(phase_name(&plan)? == step, "unexpected QC phase order");
    if step == "on-load" {
        plan.on_load(program)
    } else {
        Ok(plan)
    }
}

pub(super) fn select_blank(
    inputs: &QcInputs,
    execute: bool,
    selection: SelectionPlan,
    dir: &Path,
    review: &Value,
) -> Result<(VacantGrid, Value)> {
    let folder = dir.join("switch");
    let id = review["selection"]["selection_id"]
        .as_str()
        .context("missing selection ID")?;
    let permit = selection.authorize(id)?;
    let record = permit.record()?;
    if execute {
        live::select(permit, &folder)?;
    }
    ensure!(
        archive::member(&folder, "selection.json")? == record,
        "vacant selection review changed"
    );
    finish::intent(&folder)?;
    let source = archive::checked(&folder.join("before"))?.qc()?;
    let vacant = archive::checked(&folder.join("after"))?.vacant()?;
    let verify = inputs.selection()?.authorize(id)?;
    let check = verify.verify_vacant(&source, &vacant)?;
    ensure!(
        check["observed"]["structural_checks_passed"] == true,
        "selected QC buffer is not a verified blank"
    );
    Ok((vacant, check))
}

impl Install {
    pub fn run(self) -> Result<()> {
        let result = self.assess(self.inputs.plan()?, None)?;
        println!("{}", serde_json::to_string_pretty(&result)?);
        Ok(())
    }

    #[cfg(windows)]
    pub(crate) fn execute_reviewed(
        inputs: QcInputs,
        qc: QcPlan,
        sequence: &Value,
        expected_active: &str,
        dir: PathBuf,
    ) -> Result<Value> {
        let number = |item: &Value| -> Result<u8> {
            Ok(u8::try_from(
                item.as_u64().context("missing reviewed position")?,
            )?)
        };
        let approved = Self {
            inputs,
            via: number(&sequence["route"]["via"]["position"])?,
            program: number(&sequence["route"]["on_load"]["h90_program"])?,
            execute: true,
            muted: true,
            out: Some(dir),
            install_id: Some(
                sequence["install_id"]
                    .as_str()
                    .context("missing QC review")?
                    .to_owned(),
            ),
            verify: None,
            audit: None,
            finish_root: None,
        };
        approved.assess(qc, Some(expected_active))
    }

    // Offline callers can only choose complete or earlier separate journals.
    // Reconstruct the installation ID instead of trusting one from disk.
    pub(crate) fn audit_files(
        inputs: QcInputs,
        qc: QcPlan,
        program: u8,
        via: u8,
        dir: PathBuf,
        separate_finish: Option<PathBuf>,
    ) -> Result<Value> {
        let (verify, audit) = if separate_finish.is_some() {
            (None, Some(dir))
        } else {
            (Some(dir), None)
        };
        let review = qc.installation_sequence(&inputs.selection()?, program, via)?;
        let check = Self {
            inputs,
            via,
            program,
            execute: false,
            muted: false,
            install_id: Some(
                review["install_id"]
                    .as_str()
                    .context("missing QC installation ID")?
                    .to_owned(),
            ),
            out: None,
            verify,
            audit,
            finish_root: separate_finish,
        };
        let mut result = check.assess(qc, None)?;
        ensure!(
            result["install_id"] == review["install_id"],
            "QC review changed during verification"
        );
        result["review"] = review;
        Ok(result)
    }

    fn assess(&self, qc: QcPlan, expected_active: Option<&str>) -> Result<Value> {
        let selection = self.inputs.selection()?;
        let review = qc.installation_sequence(&selection, self.program, self.via)?;
        let Some(dir) = self
            .out
            .as_deref()
            .or(self.verify.as_deref())
            .or(self.audit.as_deref())
        else {
            ensure!(
                !self.execute && self.install_id.is_none(),
                "use --install-id with --execute or --verify"
            );
            return Ok(review);
        };
        if self.audit.is_none() {
            ensure!(
                review["install_id"]
                    == self
                        .install_id
                        .as_deref()
                        .context("missing installation ID")?,
                "stale QC installation review"
            );
            let record = serde_json::to_vec_pretty(&review)?;
            if self.execute {
                ensure!(self.muted, "mute external monitoring before installation");
                crate::stage::create(dir)?;
                crate::write_new(&dir.join("installation.json"), &record)?;
            }
            ensure!(
                archive::member(dir, "installation.json")? == record,
                "installation journal differs from review"
            );
        }
        let result=self.perform(qc,selection,dir,&review,expected_active).context(
            "QC installation incomplete. Keep the journals and inspect the current state. Never restart or restore automatically")?;
        if self.execute {
            let data = serde_json::to_string_pretty(&result)?;
            crate::write_new(&dir.join("result.json"), data.as_bytes())
                .context("installation checked but receipt failed. Use --verify, do not resend")?;
        }
        Ok(result)
    }

    /// Re-derive after live writes from the original reviewed inputs
    /// and verified journal. A previously estimated model default cannot
    /// determine a later operation.
    fn rebuild(&self, dir: &Path, review: &Value, completed: &[&str]) -> Result<WorkingPlan> {
        let qc = self.inputs.plan()?;
        ensure!(
            qc.report()["plan_id"] == review["installation_plan_id"],
            "QC source or protection evidence changed"
        );
        let mut plan = qc.working(archive::checked(&dir.join("switch/after"))?.vacant()?)?;
        for &step in completed {
            plan = replay(prepare(plan, step, self.program)?, &dir.join(step))?;
        }
        Ok(plan)
    }

    fn perform(
        &self,
        qc: QcPlan,
        selection: SelectionPlan,
        dir: &Path,
        review: &Value,
        expected_active: Option<&str>,
    ) -> Result<Value> {
        let saved = self.inputs.installed()?;
        let initial = if self.audit.is_some() {
            Value::Null
        } else {
            let path = dir.join("h90-before");
            if self.execute {
                live::read(Device::H90, Some(&path), true, true, None)?;
            }
            qc.check_install_playlist(&saved, &archive::checked(&path)?.installation_playlist()?)?
        };
        let active = initial["observation_sha256"].as_str();
        if let Some(expected) = expected_active {
            ensure!(
                active == Some(expected),
                "H90 changed between role readback and QC selection"
            );
        }
        let (blank, _) = select_blank(&self.inputs, self.execute, selection, dir, review)?;
        let mut working = qc.working(blank)?;
        let mut completed = vec![];
        let mut phases = vec![];
        let mut total = 0;
        loop {
            let step = phase_name(&working)?;
            ensure!(
                completed.len() < 4 && !completed.contains(&step),
                "QC installation did not advance"
            );
            let prepared = prepare(working, step, self.program)?;
            let phase = prepared.review();
            let id = phase["build_id"]
                .as_str()
                .context("missing QC phase review")?
                .to_owned();
            let requests = phase["request_count"]
                .as_u64()
                .context("missing QC request count")?;
            phases.push(json!({"phase":phase["phase"],"requests":requests,"build_id":id}));
            total += requests;
            completed.push(step);
            let folder = dir.join(step);
            working = if self.execute {
                live::build_working(prepared.authorize(&id)?, &folder)?;
                self.rebuild(dir, review, &completed)?
            } else {
                replay(prepared, &folder)?
            };
            if step == "on-load" {
                break;
            }
        }
        let plan = working.save(Some(self.via))?;
        ensure!(
            plan.review()["round_trip_via"] == review["route"]["via"]
                && plan.review()["on_load"]["h90_program"] == self.program
                && plan.review()["name"] == review["name"]
                && plan.review()["destination"] == review["destination"],
            "QC save or return would differ from the approved sequence"
        );
        let final_dir = self.finish_root.as_deref().unwrap_or(dir);
        let result = finish::complete(
            &plan,
            &saved,
            final_dir,
            self.execute,
            self.audit.is_some(),
            active,
        )?;
        ensure!(
            result["round_trip_checked"] == true,
            "paired QC recall missing"
        );
        Ok(
            json!({"format":"rigzen.qc-install-result","version":1,"install_id":review["install_id"],
            "offline_only":!self.execute,"separate_phase_audit":self.audit.is_some(),
            "initial_h90":initial,"phases":phases,"working_requests_verified":total,
            "build_verified":true,"finish":result,"manual_pairing_tested":false,
            "clean_device_install_proven":false,"audio_verified":false}),
        )
    }
}
