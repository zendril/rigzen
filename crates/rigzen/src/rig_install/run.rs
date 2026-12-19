use super::*;
use crate::{h90_pair, rig_audit, source::install::playlist_capture};
use rigzen_core::h90::install::RecallObservation;

fn attempt(review: &Value, version: u8) -> Value {
    json!({"format":"rigzen.rig-attempt","version":version,"rig_id":review["rig_id"],
        "muted":true,"confirm_clean":true,"confirm_pc_map":true,
        "automatic_retry":false,"continuation_allowed":false})
}

const VERSION: u8 = 2;

fn read_attempt(claim: &[u8], review: &Value) -> Result<u8> {
    for v in [VERSION, 1] {
        if claim == serde_json::to_vec_pretty(&attempt(review, v))? {
            return Ok(v);
        }
    }
    anyhow::bail!("missing or changed combined attempt record")
}

pub(crate) fn recorded_recall(dir: &Path, slot: u8) -> Result<(RecallObservation, Value)> {
    recall(dir, slot, VERSION)
}

// A trial can stop after capturing both archives and the complete event
// pair, before writing a final receipt. Recheck the evidence offline without
// creating a receipt or issuing another selection. A mismatching receipt
// must never fall back to this path.
pub(crate) fn recorded_trial(dir: &Path, slot: u8) -> Result<(RecallObservation, Value)> {
    observed_trial(dir, slot, false)
}

// A previously unsupported working control can interrupt decoding after
// a PC. Only an exact notification body match with a separate complete
// capture can establish the later observation. Never issue a second PC.
pub(crate) fn recorded_library(dir: &Path, slot: u8) -> Result<(RecallObservation, Value)> {
    observed_trial(dir, slot, true)
}

fn observed_trial(dir: &Path, slot: u8, library: bool) -> Result<(RecallObservation, Value)> {
    if crate::h90_library_create::result_recorded(dir)? {
        return recorded_recall(dir, slot);
    }
    ensure!(
        dir.symlink_metadata()?.is_dir(),
        "expected H90 trial journal"
    );
    let log = RecallObservation {
        before: playlist_capture(&dir.join("before"))?,
        after: playlist_capture(&dir.join("after"))?,
        intent: archive::member(dir, "intent.json")?,
    };
    let intent: Value = serde_json::from_slice(&log.intent)?;
    ensure!(
        intent["slot"] == slot
            && if library {
                intent["format"] == "rigzen.h90-library-selection"
                    && intent["library_trial"] == "recall"
            } else {
                intent["pair_trial"] == "recall_trial"
            },
        "missing exact trial recall intent"
    );
    let events = archive::member(dir, "events.syx")?;
    let observed = log.selection_receipt(
        slot,
        Some((
            &archive::member(&dir.join("after"), "snapshot.syx")?,
            &events,
        )),
    )?;
    ensure!(
        if library {
            observed["working_identity_and_labels_match"] == true
                && observed["routing_match"] == true
                && observed["saved_positions_compared"] == 99
        } else {
            observed["trial_readback_rounding"].is_object()
        },
        "missing completed H90 trial receipt"
    );
    Ok((log, observed["feedback"].clone()))
}

fn recall(dir: &Path, slot: u8, version: u8) -> Result<(RecallObservation, Value)> {
    ensure!(
        dir.symlink_metadata()?.is_dir(),
        "expected a private role observation"
    );
    let log = RecallObservation {
        before: playlist_capture(&dir.join("before")).context("missing or invalid pre-selection H90 archive")?,
        intent: archive::member(dir, "intent.json").context("missing H90 selection intent")?,
        after: playlist_capture(&dir.join("after")).with_context(||format!("missing or invalid readback after H90 selection {slot}. Inspect the journal without resending"))?,
    };
    let events = match dir.join("events.syx").symlink_metadata() {
        Ok(meta) => {
            ensure!(
                version == VERSION && meta.is_file(),
                "unexpected H90 event file"
            );
            Some(archive::member(dir, "events.syx")?)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    if version == 1 {
        // Older runs required silence and did not record the selection window.
        if dir.join("result.json").try_exists()? {
            let result: Value = serde_json::from_slice(&archive::member(dir, "result.json")?)?;
            ensure!(
                result.get("feedback").is_none(),
                "unexpected events in legacy recall"
            );
        }
        return Ok((log, Value::Null));
    }
    let result = match events {
        Some(events) => log.selection_receipt(
            slot,
            Some((
                &archive::member(&dir.join("after"), "snapshot.syx")?,
                &events,
            )),
        )?,
        None => log.selection_receipt(slot, None)?,
    };
    ensure!(
        archive::member(dir, "result.json")
            .context("missing H90 selection receipt. Do not retry")?
            == serde_json::to_vec_pretty(&result)?,
        "H90 recall result differs from the observation"
    );
    Ok((log, result["feedback"].clone()))
}

fn verify_imports(
    root: &Path,
    pair: rigzen_core::h90::install::Pair,
) -> Result<rigzen_core::h90::install::PairReceipt> {
    let dir = root.join(PAIR);
    ensure!(
        dir.symlink_metadata()?.is_dir()
            && archive::member(&dir, "pair.json")? == serde_json::to_vec_pretty(pair.review())?,
        "unexpected H90 pair review"
    );
    pair.verify(|slot| h90_pair::observation(&dir.join(format!("slot-{slot:02}"))))
}

fn recall_intent(root: &Path, role: &str) -> Result<Vec<u8>> {
    let dir = root.join(role);
    ensure!(
        dir.symlink_metadata()?.is_dir(),
        "expected an H90 role folder"
    );
    let intent = archive::member(&dir, "intent.json")?;
    ensure!(
        intent == archive::member(root, &format!("{role}.attempt.json"))?,
        "H90 attempt marker differs from intent"
    );
    Ok(intent)
}

impl Session<'_> {
    /// A different, later survey is evidence of observed state only. It
    /// never fills the missing session folder or enters the execution path.
    pub(super) fn inspect_recall(self, survey: &Path) -> Result<Value> {
        let Self {
            root,
            plan,
            request,
        } = self;
        let version = read_attempt(&archive::member(root, ATTEMPT)?, plan.review())?;
        ensure!(
            !super::status::exists(root, QC, true)?
                && !super::status::exists(root, "result.json", false)?,
            "QC installation or final record already exists"
        );
        let start = archive::checked(&root.join("qc-preflight"))?.qc()?;
        let [load, manual] = request.slots;
        let second = request.role(manual)?;
        let (prior, slot) = if super::status::exists(root, second, true)? {
            let previous = request.role(load)?;
            recall_intent(root, previous)?;
            let (log, _) = recall(&root.join(previous), load, version)?;
            (Some(log), manual)
        } else {
            ensure!(
                !super::status::exists(root, &format!("{second}.attempt.json"), false)?,
                "missing later H90 journal"
            );
            (None, load)
        };
        let role = request.role(slot)?;
        let intent = recall_intent(root, role)?;
        let dir = root.join(role);
        let mut allowed = vec!["before", "intent.json"];
        let has_events = super::status::exists(&dir, "events.syx", false)?;
        if has_events {
            ensure!(version == VERSION, "unexpected events in earlier session");
            allowed.push("events.syx");
        }
        let names = std::fs::read_dir(&dir)?
            .map(|entry| Ok(entry?.file_name()))
            .collect::<std::io::Result<std::collections::BTreeSet<_>>>()?;
        ensure!(
            names == allowed.into_iter().map(std::ffi::OsString::from).collect(),
            "expected a missing readback without conflicting or later evidence"
        );
        let (first, active, last, record) = rig_audit::inventory(survey, false)?;
        let pending = RecallObservation {
            before: playlist_capture(&dir.join("before"))?,
            intent,
            after: active,
        };
        let mut report = plan.inspect_recall(
            &start,
            (&first, &last),
            |p| verify_imports(root, p),
            prior.as_ref(),
            &pending,
        )?;
        if has_events {
            report["feedback"] = pending.after.check_recall_events(
                slot,
                &archive::member(&survey.join("h90"), "snapshot.syx")?,
                &archive::member(&dir, "events.syx")?,
            )?;
        }
        report["host_read_windows_checked"] = true.into();
        report["survey_record_sha256"] = record.into();
        report["intent_sha256"] = rigzen_core::digest(&pending.intent).into();
        report["intent_time_verified"] = false.into();
        report["attempt_version"] = version.into();
        Ok(report)
    }

    fn verify_run(self, input: Input) -> Result<Value> {
        let Self {
            root,
            plan,
            request,
        } = self;
        let review = plan.review();
        let version = read_attempt(&archive::member(root, ATTEMPT)?, review)?;
        let mut windows = Vec::new();
        let id = review["rig_id"].clone();
        let start = archive::checked(&root.join("qc-preflight"))?.qc()?;
        let checked = plan.verify(
            &start,
            |pair| verify_imports(root, pair),
            |slot| {
                if version == VERSION {
                    recall_intent(root, request.role(slot)?)?;
                }
                let (observation, feedback) =
                    recall(&root.join(request.role(slot)?), slot, version)?;
                windows.push(json!({"slot":slot,"feedback":feedback}));
                Ok(observation)
            },
        )?;
        let inputs = request.qc_inputs(root, input.clone());
        let expected = checked.qc_sequence(&inputs.plan()?, &inputs.selection()?)?;
        let audit = rig_audit::Inputs::check_session(input, root.join(EVIDENCE))?;
        ensure!(
            audit["qc"]["review"] == expected
                && &audit["h90"] == checked.report()
                && audit["qc"]["initial_h90"]["observation_sha256"]
                    == checked.report()["program_observations"]["manual"]["observation_sha256"],
            "combined run differs from the independently reconstructed histories"
        );
        let mut receipt = json!({"format":"rigzen.rig-install-result","version":version,"rig_id":id,
            "verified":audit["verified"],"combined_journals_checked":true,
            "prior_matches":audit["prior_matches"],"limitations":audit["limitations"],
            "hardware_acceptance_passed":false,"manual_review":audit["manual_review"],
            "source_sha256":audit["source_sha256"],"qc_install_id":expected["install_id"],
            "h90_pair_id":checked.report()["pair_id"],"audit_sha256":rigzen_core::digest(&serde_json::to_vec(&audit)?),
            "independent_saved_qc_bytes_verified":false,"device_write_allowed":false,
            "physical_midi_delivery_proven":false,"audio_verified":false});
        if version == VERSION {
            receipt["h90_selection_windows"] = windows.into();
        }
        Ok(receipt)
    }

    pub(super) fn verify(self, input: Input) -> Result<Value> {
        let dir = self.root;
        let mut result = self.verify_run(input)?;
        if dir.join("result.json").try_exists()? {
            ensure!(
                archive::member(dir, "result.json")? == serde_json::to_vec_pretty(&result)?,
                "stored rig receipt differs from verified journals"
            );
        }
        result["offline_only"] = true.into();
        Ok(result)
    }

    #[cfg(not(windows))]
    pub(super) fn execute(
        self,
        _input: Input,
        _id: &str,
        _muted: bool,
        _clean: bool,
        _pc: bool,
    ) -> Result<Value> {
        anyhow::bail!("combined experimental delivery requires native Windows")
    }

    #[cfg(windows)]
    pub(super) fn execute(
        self,
        input: Input,
        id: &str,
        muted: bool,
        clean: bool,
        confirmed_pc_map: bool,
    ) -> Result<Value> {
        use crate::{Device, live, qc_build};
        use rigzen_core::source::RigConfirmation;
        let Self {
            root,
            request,
            plan,
        } = self;
        let approval = RigConfirmation {
            rig_id: id,
            muted,
            clean,
            confirmed_pc_map,
        };
        plan.check_confirmation(&approval)?;
        // An interrupted run can never be resumed by pointing at an empty
        // child folder. Require exactly the sealed inputs before claiming it.
        let names = std::fs::read_dir(root)?
            .map(|e| Ok(e?.file_name()))
            .collect::<Result<std::collections::BTreeSet<_>>>()?;
        ensure!(
            names
                == [
                    REQUEST,
                    EVIDENCE,
                    REVIEW,
                    "qc-before",
                    "qc-check",
                    "h90-before",
                    STAGE
                ]
                .map(std::ffi::OsString::from)
                .into(),
            "unexpected or prior installation files. Inspect the session without retrying"
        );
        persist(root, ATTEMPT, &attempt(plan.review(), VERSION))?;
        let preflight = root.join("qc-preflight");
        live::read(Device::Qc, Some(&preflight), false, true, None)?;
        let start = archive::checked(&preflight)?.qc()?;
        let checked=plan.deliver(approval,&start,|pair,pair_id|{
            h90_pair::Install::execute_reviewed(pair,pair_id,&root.join(PAIR),&root.join(STAGE))
        },|slot,permit|{
            let role=request.role(slot)?;
            let path=root.join(role);
            live::h90_role(permit,&path,&root.join(format!("{role}.attempt.json")))?;
            Ok(recall(&path,slot,VERSION)?.0)
        }).context("installation stopped before QC selection. Inspect the journals and both devices without retrying")?;

        let inputs = request.qc_inputs(root, input.clone());
        let qc = inputs.plan()?;
        let sequence = checked.qc_sequence(&qc, &inputs.selection()?)?;
        let active = checked.report()["program_observations"]["manual"]["observation_sha256"]
            .as_str()
            .context("missing active H90 evidence")?;
        qc_build::Install::execute_reviewed(inputs, qc, &sequence, active, root.join(QC))?;
        // Read the original files and the entire history back independently.
        let session = Session::open(root, &input)?;
        ensure!(
            session.plan.review()["rig_id"] == id,
            "review changed during installation"
        );
        let receipt=session.verify_run(input).context(
            "operations ended but final verification is incomplete. Preserve the session and do not repeat")?;
        persist(root, "result.json", &receipt)
            .context("verified run but no final receipt. Use --verify without resending")?;
        Ok(receipt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn attempt_format_preserves_old_silence_rules_and_binds_new_event_checks() -> Result<()> {
        let review = json!({"rig_id":"example"});
        for v in [1, VERSION] {
            let mut record = attempt(&review, v);
            let bytes = serde_json::to_vec_pretty(&record)?;
            assert_eq!(read_attempt(&bytes, &review)?, v);
            assert!(read_attempt(&bytes, &json!({"rig_id":"other"})).is_err());
            record["automatic_retry"] = Value::Bool(true);
            assert!(read_attempt(&serde_json::to_vec_pretty(&record)?, &review).is_err());
        }
        let unsupported = serde_json::to_vec_pretty(&attempt(&review, VERSION + 1))?;
        assert!(read_attempt(&unsupported, &review).is_err());
        Ok(())
    }
}
