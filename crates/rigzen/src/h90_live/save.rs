//! Save, recall and return each have their own approval and durable claim.
//! No path is taken from a live document or a receipt.
use super::{Library, LiveSession, LiveTone, NativeLibrary, archive, open, read};
use crate::h90_library_create as create;
use anyhow::{Context, Result, ensure};
use clap::Args;
use rigzen_core::h90::install::{
    LibraryCreation, LiveSaved, RecallObservation, RecordedRecall, Selection,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
mod inventory;
pub(crate) use inventory::RecordedSave;

#[derive(Args)]
#[command(group(clap::ArgGroup::new("recall_journal").args(["verify", "return_from"]).multiple(true)))]
pub(crate) struct Save {
    /// Accepted live tone YAML or JSON, including every net working change.
    source: PathBuf,
    #[arg(long)]
    library: PathBuf,
    /// Original verified library recall.
    #[arg(long)]
    selection: PathBuf,
    /// Verified live revisions, earliest first.
    #[arg(long, required = true)]
    history: Vec<PathBuf>,
    /// New, unused program title.
    #[arg(long)]
    name: String,
    /// Inactive INIT destination, unchanged throughout the reviews.
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=99))]
    slot: u8,
    /// Private review directory. Reuse it unchanged for execution and verification.
    #[arg(long, required_unless_present = "simulate")]
    stage: Option<PathBuf>,
    /// Offline check without creating a review folder or approval.
    #[arg(long, conflicts_with_all = ["stage", "execute", "verify", "recall"])]
    simulate: bool,
    /// Review recalling this verified save instead of importing again.
    #[arg(long)]
    recall: Option<PathBuf>,
    /// Review returning home after this recorded recall of the save.
    #[arg(long, requires = "recall")]
    return_from: Option<PathBuf>,
    /// Inspect a failed tone comparison offline or review a separate return home.
    #[arg(long, requires_all = ["recall", "recall_journal"], conflicts_with = "leave_saved_edit")]
    inspect_differences: bool,
    /// Compare a failed first recall with a later h90-select journal of the same saved tone. Repeatable.
    #[arg(long, requires_all = ["inspect_differences", "verify"], conflicts_with_all = ["execute","return_from"])]
    compare_recall: Vec<PathBuf>,
    /// Verify one save, recall or return journal offline.
    #[arg(long, conflicts_with = "execute")]
    verify: Option<PathBuf>,
    /// Windows only. Perform one separately reviewed import or selection.
    #[arg(long, requires_all = ["approve", "muted", "out", "consent"])]
    execute: bool,
    /// Exact save_id or selection_id for this operation only.
    #[arg(long, requires = "execute")]
    approve: Option<String>,
    /// Confirm isolated monitoring and no competing clients.
    #[arg(long, requires = "execute")]
    muted: bool,
    /// Confirm the reviewed inactive INIT may be used for this new program.
    #[arg(
        long,
        requires = "execute",
        group = "consent",
        conflicts_with = "recall"
    )]
    confirm_init: bool,
    /// Consent to leave the exact marked edit after verifying the save.
    #[arg(long, requires_all = ["execute", "recall", "confirm_pc_map"], group = "consent", conflicts_with = "return_from")]
    leave_saved_edit: bool,
    /// Confirm no unsaved edits before returning home.
    #[arg(long, requires_all = ["execute", "return_from", "confirm_pc_map"], group = "consent")]
    confirm_clean: bool,
    /// Confirm isolated channel 1 with linear mapping, PC 0 selecting slot 1.
    #[arg(long, requires_all = ["execute", "recall"])]
    confirm_pc_map: bool,
    /// New private journal folder for this single operation.
    #[arg(long, requires = "execute")]
    out: Option<PathBuf>,
}

// Used by both MCP and CLI. In-memory identifiers cannot approve delivery.
pub(super) fn simulate(
    session: &LiveSession,
    library: &Library,
    tone: &LiveTone,
    name: &str,
    slot: u8,
) -> Result<Value> {
    let plan = session.prepare_save(tone, library, name, slot, None)?;
    let result = plan.simulate()?;
    let review = plan.preview();
    Ok(
        json!({"format":"rigzen.h90.live-save-rehearsal","version":1,
        "slot":slot,"name":name,"live":review["live"],"saved_tone":review["saved_tone"],
        "save_projection":session.save_projection(library)?,
        "aliases_before":review["aliases_before"],"init_sha256":review["init_sha256"],
        "simulated":true,"simulated_submissions":result["simulated_submissions"],
        "other_slots_unchanged":result["other_slots_unchanged"],
        "device_access":false,"device_writes":0,"saved":false,"recall_verified":false}),
    )
}

fn replay_save<'a>(
    review: &LibraryCreation<'a>,
    run: &Path,
    marker: &Path,
) -> Result<(LiveSaved<'a>, Value)> {
    let log = create::observed(review, run, Some(marker))?;
    let saved = review.saved_live(&log.before, &log.intent, log.after, &log.response)?;
    let mut report = saved.receipt().clone();
    create::check_receipt(run, &mut report)?;
    report["saved_tone"] = review.preview()["saved_tone"].clone();
    Ok((saved, report))
}

fn selection_marker(parent: &Path, plan: &Selection<'_>) -> Result<PathBuf> {
    let id = plan.preview()["selection_id"]
        .as_str()
        .context("missing H90 selection review")?;
    Ok(parent.join(format!("h90-select-{id}.attempt.json")))
}

fn selection_log(run: &Path, marker: &Path, slot: u8) -> Result<(RecallObservation, Value)> {
    let log = read_selection(run)?;
    let receipt = check_selection(run, marker, slot, &log)?;
    Ok((log, receipt))
}

fn read_selection(run: &Path) -> Result<RecallObservation> {
    ensure!(
        run.symlink_metadata()?.is_dir(),
        "expected an H90 selection journal"
    );
    Ok(RecallObservation {
        before: archive::checked(&run.join("before"))?.installation_playlist()?,
        intent: archive::member(run, "intent.json")?,
        after: archive::checked(&run.join("after"))?.installation_playlist()?,
    })
}

fn check_selection(run: &Path, marker: &Path, slot: u8, log: &RecallObservation) -> Result<Value> {
    ensure!(
        marker.symlink_metadata()?.is_file() && read(marker)? == log.intent,
        "H90 selection attempt and journal differ"
    );
    let events = archive::member(run, "events.syx")?;
    let snapshot = archive::member(&run.join("after"), "snapshot.syx")?;
    let mut receipt = log.selection_receipt(slot, Some((&snapshot, &events)))?;
    ensure!(
        receipt["feedback"]["working_body_match"] == true
            && receipt["feedback"]["property_value_match"] == true,
        "missing matching H90 recall notifications"
    );
    create::check_receipt(run, &mut receipt)?;
    Ok(receipt)
}

// Use the original attempt record and receipt checks. The core independently
// recomputes the complete selection review from the verified reference.
pub(super) fn reference_recall(run: &Path) -> Result<RecordedRecall> {
    let log = read_selection(run)?;
    let intent: Value = serde_json::from_slice(&log.intent)?;
    let id = intent["selection_id"]
        .as_str()
        .context("missing H90 selection ID")?;
    let slot = serde_json::from_value(intent["slot"].clone())?;
    ensure!(
        id.len() == 64
            && id.bytes().all(|b| b.is_ascii_hexdigit())
            && (1..=99).contains(&slot)
            && intent["library_trial"] == "recall",
        "expected an outward H90 reference selection"
    );
    let full = std::path::absolute(run)?;
    let marker = full
        .parent()
        .context("missing H90 selection parent")?
        .join(format!("h90-select-{id}.attempt.json"));
    check_selection(run, &marker, slot, &log)?;
    recorded(run, log)
}

pub(crate) fn recorded(run: &Path, log: RecallObservation) -> Result<RecordedRecall> {
    let after = run.join("after");
    Ok(RecordedRecall {
        log,
        read: archive::checked(&after)?.working_observation()?,
        snapshot: archive::member(&after, "snapshot.syx")?,
        events: archive::member(run, "events.syx")?,
    })
}

fn recalled<'a>(
    saved: &LiveSaved<'_>,
    log: &'a RecallObservation,
    run: &Path,
    inspect_differences: bool,
) -> Result<(Value, Selection<'a>)> {
    let after = run.join("after");
    let read = archive::checked(&after)?.working_observation()?;
    let snapshot = archive::member(&after, "snapshot.syx")?;
    let events = archive::member(run, "events.syx")?;
    if inspect_differences {
        saved.inspect_recall(log, &read, &snapshot, &events)
    } else {
        saved.recalled(log, &read, &snapshot, &events)
    }
}

fn note_return(result: &mut Value, preview: &Value) {
    result["returned_home"] = true.into();
    let proof = &preview["library_save"];
    if let Some(differences) = proof.get("recall_differences") {
        result["returned_after_differences"] = true.into();
        result["recall_verified"] = false.into();
        result["auditioned_controls_match"] = false.into();
        result["edited_targets_match"] = proof["edited_targets_match"].clone();
        result["recall_differences"] = differences.clone();
    }
}

impl Save {
    pub(crate) fn run(self) -> Result<Value> {
        ensure!(
            !self.inspect_differences
                || self.recall.is_some()
                    && (self.return_from.is_some() || self.verify.is_some() && !self.execute),
            "inspection requires a recorded recall and only permits a separate return"
        );
        let source = read(&self.source)?;
        let tone = LiveTone::parse(&source)?;
        let (session, library) = open(&source, &self.library, &self.selection, &self.history)?;
        if self.simulate {
            return simulate(&session, &library, &tone, &self.name, self.slot);
        }
        let stage = self.stage.as_deref().context("missing H90 save review")?;
        let prepare =
            |candidate| session.prepare_save(&tone, &library, &self.name, self.slot, candidate);
        if self.recall.is_none() && !self.execute && self.verify.is_none() && !stage.try_exists()? {
            create::stage_review(stage, &prepare(None)?)?;
        }
        let reviewed = || -> Result<_> {
            ensure!(
                stage.symlink_metadata()?.is_dir(),
                "expected an H90 save review folder"
            );
            let review = prepare(Some(archive::member(stage, "candidate.pgm90")?))?;
            create::check_files(stage, &review)?;
            Ok(review)
        };
        let review = reviewed()?;
        let id = review.preview()["save_id"]
            .as_str()
            .context("missing H90 save approval")?;
        let marker = create::attempt(stage, id)?;
        if let Some(run) = &self.recall {
            let (saved, report) = replay_save(&review, run, &marker)?;
            let parent = marker.parent().context("missing H90 review parent")?;
            // Re-evaluate the recorded audition using the active rules
            // without changing a signed recall or its original verdict.
            let inspection = |mut result: Value| {
                if self.verify.is_some()
                    && self.inspect_differences
                    && result["recall_comparison"]["recovery"].is_object()
                    && let Ok(projection) = session.save_projection(&library)
                {
                    result["recall_comparison"]["audition_projection"] = projection;
                }
                result
            };
            if !self.compare_recall.is_empty() {
                let draft = NativeLibrary::new(&library)?.compile(
                    &serde_json::to_vec(&report["saved_tone"]["definition"])?,
                    None,
                )?;
                let run = self
                    .verify
                    .as_deref()
                    .context("missing failed H90 recall")?;
                let mut reconstructed = report["reconstructed_from_observations"] == true;
                let mut load = |dir: &Path, log, marker: PathBuf| {
                    let receipt = check_selection(dir, &marker, self.slot, &log)?;
                    reconstructed |= receipt["reconstructed_from_observations"] == true;
                    recorded(dir, log)
                };
                let first = load(
                    run,
                    read_selection(run)?,
                    selection_marker(parent, &saved.recall()?)?,
                )?;
                let later = self.compare_recall.iter().map(|dir| {
                    // Normal h90-select journals keep the attempt claim next
                    // to the output directory. Recompute its ID from the draft.
                    let full = std::path::absolute(dir)?;
                    let parent = full.parent().context("missing H90 selection parent")?;
                    let log = read_selection(dir)?;
                    let plan = draft.library_selection(&log.before, self.slot)?;
                    let marker = selection_marker(parent, &plan)?;
                    load(dir, log, marker)
                });
                let mut result = saved.compare_recalls(&draft, &library, &first, later)?;
                if reconstructed {
                    result["reconstructed_from_observations"] = true.into();
                }
                return Ok(inspection(self.report(result)));
            }
            return self.selection_step(&saved, parent).map(inspection);
        }
        if let Some(run) = &self.verify {
            return Ok(self.report(replay_save(&review, run, &marker)?.1));
        }
        ensure!(
            !marker.try_exists()?,
            "H90 save already attempted. Use --verify without resending"
        );
        if !self.execute {
            let mut preview = review.preview().clone();
            preview["save_projection"] = session.save_projection(&library)?;
            return Ok(preview);
        }
        let approval = self
            .approve
            .as_deref()
            .context("missing H90 save approval")?;
        let permit = review.authorize_save(approval, self.muted, self.confirm_init)?;
        let out = self.out.as_deref().context("missing H90 save journal")?;
        #[cfg(windows)]
        {
            crate::live::h90_library_create(permit, out, &marker)?;
            let (_, mut result) = replay_save(&reviewed()?, out, &marker)
                .context("H90 save could not be reverified. Inspect without resending")?;
            ensure!(
                result["save_id"] == approval,
                "H90 save review changed. Do not retry"
            );
            result["saved"] = true.into();
            result["submission_count"] = 1.into();
            Ok(self.report(result))
        }
        #[cfg(not(windows))]
        {
            let _ = (permit, out);
            anyhow::bail!("live H90 saves require Windows")
        }
    }

    fn report(&self, mut value: Value) -> Value {
        value["offline_verification"] = (!self.execute).into();
        value["device_access"] = self.execute.into();
        value
    }

    fn selection_step(&self, saved: &LiveSaved<'_>, parent: &Path) -> Result<Value> {
        let returning = self
            .return_from
            .as_deref()
            .map(|run| -> Result<_> {
                let marker = selection_marker(parent, &saved.recall()?)?;
                Ok((run, selection_log(run, &marker, self.slot)?.0))
            })
            .transpose()?;
        let review = || match &returning {
            None => saved.recall(),
            Some((run, log)) => Ok(recalled(saved, log, run, self.inspect_differences)?.1),
        };
        let plan = review()?;
        let marker = selection_marker(parent, &plan)?;
        let slot = serde_json::from_value(plan.preview()["slot"].clone())?;
        let verify = |out: &Path| -> Result<Value> {
            let (log, receipt) = selection_log(out, &marker, slot)?;
            let mut report = if returning.is_some() {
                let home = review()?;
                let mut result = home.verify(&log)?;
                result["feedback"] = receipt["feedback"].clone();
                note_return(&mut result, home.preview());
                result["save_id"] = saved.receipt()["save_id"].clone();
                result
            } else if self.inspect_differences {
                saved.diagnose_recall(&recorded(out, log)?)?
            } else {
                recalled(saved, &log, out, false)?.0
            };
            if receipt["reconstructed_from_observations"] == true {
                report["reconstructed_from_observations"] = true.into();
            }
            Ok(self.report(report))
        };
        if let Some(run) = &self.verify {
            return verify(run);
        }
        ensure!(
            !marker.try_exists()?,
            "H90 selection already attempted. Use --verify without resending"
        );
        if !self.execute {
            return Ok(plan.preview().clone());
        }
        #[cfg(windows)]
        {
            let id = self
                .approve
                .as_deref()
                .context("missing H90 selection approval")?;
            let out = self
                .out
                .as_deref()
                .context("missing H90 selection journal")?;
            let send = |permit: rigzen_core::h90::install::RecallPermit<'_>| {
                crate::live::h90_role(permit, out, &marker)
            };
            if returning.is_some() {
                plan.deliver(
                    id,
                    self.muted,
                    self.confirm_clean,
                    self.confirm_pc_map,
                    send,
                )?;
            } else {
                plan.leave_saved_edit(
                    id,
                    self.muted,
                    self.leave_saved_edit,
                    self.confirm_pc_map,
                    send,
                )?;
            }
            verify(out).context("H90 selection could not be reverified. Inspect without resending")
        }
        #[cfg(not(windows))]
        anyhow::bail!("live H90 selection requires Windows")
    }
}

#[cfg(test)]
mod tests {
    use crate::Cli;
    use clap::Parser;
    use serde_json::json;

    #[test]
    fn returning_home_does_not_certify_a_different_tone() {
        let mut exact = json!({});
        super::note_return(
            &mut exact,
            &json!({"library_save": {"recall_verified":false}}),
        );
        assert_eq!(exact, json!({"returned_home":true}));
        for matches in [true, false] {
            let differences = json!([{"side":"A","property":"subdivision"}]);
            let preview = json!({"library_save":{
                "recall_verified":false, "edited_targets_match":matches,
                "recall_differences":differences
            }});
            let mut result = json!({});
            super::note_return(&mut result, &preview);
            assert_eq!(result["returned_home"], true);
            assert_eq!(result["returned_after_differences"], true);
            assert_eq!(result["recall_verified"], false);
            assert_eq!(result["auditioned_controls_match"], false);
            assert_eq!(result["edited_targets_match"], matches);
            assert_eq!(result["recall_differences"], differences);
        }
    }

    #[test]
    fn persistent_intent_and_each_selection_have_disjoint_consent() {
        let parse = |extra: &[&str]| {
            Cli::try_parse_from(
                [
                    "rigzen",
                    "h90-live-save",
                    "tone.yaml",
                    "--library",
                    "library",
                    "--selection",
                    "trial",
                    "--history",
                    "first",
                    "--name",
                    "Keep",
                    "--slot",
                    "41",
                ]
                .into_iter()
                .chain(extra.iter().copied()),
            )
        };
        assert!(parse(&["--simulate"]).is_ok());
        assert!(parse(&[]).is_err());
        let parse = |extra: &[&str]| parse(&[&["--stage", "review"][..], extra].concat());
        let execute = [
            "--execute",
            "--approve",
            "id",
            "--muted",
            "--out",
            "attempt",
        ];
        let recall = ["--recall", "save"];
        let home = ["--recall", "save", "--return-from", "recalled"];
        let consent = [
            &["--confirm-init"][..],
            &["--leave-saved-edit", "--confirm-pc-map"],
            &["--confirm-clean", "--confirm-pc-map"],
        ];
        let inspect = |args: &[&str]| parse(&[&["--inspect-differences"][..], args].concat());
        assert!(inspect(&[]).is_err());
        assert!(inspect(&["--verify", "saved"]).is_err());
        assert!(inspect(&recall).is_err());
        assert!(inspect(&[&recall[..], &["--verify", "recalled"]].concat()).is_ok());
        assert!(inspect(&home).is_ok());
        assert!(inspect(&[&home[..], &["--verify", "returned"]].concat()).is_ok());
        let compare = ["--compare-recall", "again"];
        let verified = ["--verify", "first"];
        assert!(inspect(&[&recall[..], &verified, &compare, &compare].concat()).is_ok());
        assert!(parse(&[&recall[..], &verified, &compare].concat()).is_err());
        assert!(inspect(&[&recall[..], &compare].concat()).is_err());
        assert!(inspect(&[&home[..], &verified, &compare].concat()).is_err());
        assert!(inspect(&[&home[..], &execute, consent[2], &compare].concat()).is_err());
        for (i, base) in [&[][..], &recall, &home].into_iter().enumerate() {
            assert!(parse(base).is_ok());
            assert!(parse(&[base, &["--verify", "run"]].concat()).is_ok());
            assert!(parse(&[base, &["--simulate"]].concat()).is_err());
            for (k, flags) in consent.iter().enumerate() {
                assert!(parse(&[base, *flags].concat()).is_err());
                assert_eq!(parse(&[base, &execute, *flags].concat()).is_ok(), i == k);
            }
            let valid = [base, &execute, consent[i]].concat();
            assert_eq!(inspect(&valid).is_ok(), i == 2);
            assert!(parse(&[&valid[..], &["--verify", "run"]].concat()).is_err());
            for option in base.len()..valid.len() {
                let mut bad = valid.clone();
                bad.remove(option);
                assert!(parse(&bad).is_err(), "{bad:?}");
            }
        }
        assert!(parse(&["--return-from", "recalled"]).is_err());
        assert!(parse(&["--execute", "--approve", "id", "--out", "run", "--muted"]).is_err());
    }
}
