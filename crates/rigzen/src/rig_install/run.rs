use super::*;
use crate::{h90_pair, rig_audit, source::install::playlist_capture};
use rigzen_core::h90::install::RecallObservation;

fn attempt(review: &Value) -> Value {
    json!({"format":"rigzen.rig-attempt","version":1,"rig_id":review["rig_id"],
        "muted":true,"confirm_clean":true,"confirm_pc_map":true,
        "automatic_retry":false,"continuation_allowed":false})
}

fn recall(dir: &Path) -> Result<RecallObservation> {
    ensure!(
        dir.symlink_metadata()?.is_dir(),
        "expected a private role observation"
    );
    Ok(RecallObservation {
        before: playlist_capture(&dir.join("before"))?,
        intent: archive::member(dir, "intent.json")?,
        after: playlist_capture(&dir.join("after"))?,
    })
}

impl Session<'_> {
    fn verify_run(self, input: Input) -> Result<Value> {
        let Self {
            root,
            plan,
            request,
        } = self;
        let review = plan.review();
        ensure!(
            archive::member(root, ATTEMPT)? == serde_json::to_vec_pretty(&attempt(review))?,
            "missing or changed combined attempt record"
        );
        let id = review["rig_id"].clone();
        let start = archive::checked(&root.join("qc-preflight"))?.qc()?;
        let checked = plan.verify(
            &start,
            |pair| {
                let dir = root.join(PAIR);
                ensure!(
                    dir.symlink_metadata()?.is_dir()
                        && archive::member(&dir, "pair.json")?
                            == serde_json::to_vec_pretty(pair.review())?,
                    "unexpected H90 pair review"
                );
                pair.verify(|slot| h90_pair::observation(&dir.join(format!("slot-{slot:02}"))))
            },
            |slot| recall(&root.join(request.role(slot)?)),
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
        Ok(
            json!({"format":"rigzen.rig-install-result","version":1,"rig_id":id,
            "verified":audit["verified"],"combined_journals_checked":true,
            "prior_matches":audit["prior_matches"],"limitations":audit["limitations"],
            "hardware_acceptance_passed":false,"manual_review":audit["manual_review"],
            "source_sha256":audit["source_sha256"],"qc_install_id":expected["install_id"],
            "h90_pair_id":checked.report()["pair_id"],"audit_sha256":rigzen_core::digest(&serde_json::to_vec(&audit)?),
            "independent_saved_qc_bytes_verified":false,"device_write_allowed":false,
            "physical_midi_delivery_proven":false,"audio_verified":false}),
        )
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
        persist(root, ATTEMPT, &attempt(plan.review()))?;
        let preflight = root.join("qc-preflight");
        live::read(Device::Qc, Some(&preflight), false, true, None)?;
        let start = archive::checked(&preflight)?.qc()?;
        let checked=plan.deliver(approval,&start,|pair,pair_id|{
            h90_pair::Install::execute_reviewed(pair,pair_id,&root.join(PAIR),&root.join(STAGE))
        },|slot,permit|{
            let role=request.role(slot)?;
            let path=root.join(role);
            live::h90_role(permit,&path,&root.join(format!("{role}.attempt.json")))?;
            recall(&path)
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
