//! Bind the H90 saves, direct role checks and QC construction together.
//! Neither simulated H90 roles nor a future QC installation ID are permits.
//! Only verified post-import observations can fill in the deferred fields.
use super::{Installer, Playlist, Policy, QcPlan};
use crate::{
    capture::{Qc, SelectionPermit, SelectionPlan},
    digest,
    h90::install::{Pair, PairInput, PairReceipt, RecallObservation, RecallPermit, Staged},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

pub struct RigTargets {
    pub before: Qc,
    pub check: Qc,
    pub selection: SelectionPlan,
    pub position: u8,
    pub via: u8,
    pub allow_existing_sounds: bool,
}

pub struct RigPlan {
    pair: Pair,
    start: SelectionPermit,
    order: [u8; 2],
    via: u8,
    review: Value,
}

pub struct RigConfirmation<'a> {
    pub rig_id: &'a str,
    pub muted: bool,
    pub clean: bool,
    pub confirmed_pc_map: bool,
}

pub struct CheckedPrograms {
    review: Value,
    receipt: PairReceipt,
    via: u8,
    order: [u8; 2],
}

impl Installer {
    pub fn rig_plan(
        &self,
        targets: RigTargets,
        playlist: &Playlist,
        policy: &Policy,
        stage: Staged,
    ) -> Result<RigPlan> {
        let (key, roles, _) = self.paired_roles()?;
        let order = self.h90_pair_order()?;
        ensure!(
            policy.allowed == order.into(),
            "allow exactly the two declared H90 destinations"
        );
        let mapping = roles.on_preset_load;
        ensure!(
            mapping.channel == 1
                && mapping.first_pc == 0
                && roles.manual.is_some_and(|role| role.scene != 'A'),
            "combined installation requires channel 1, PC 0 for slot 1 and a separate manual scene"
        );
        let RigTargets {
            before,
            check,
            selection,
            position,
            via,
            allow_existing_sounds,
        } = targets;
        let coverage = self.readiness(Some(&check), Some(playlist), None)?;
        ensure!(
            coverage["summary"]["presets_with_creation_blockers"] == 0,
            "source not supported for combined installation. Check source install readiness"
        );
        let current = &coverage["presets"][key]["working_comparison"];
        let mut unresolved = !current["settings_match"].is_boolean();
        let mut existing = current["settings_match"] == true;
        for slot in order {
            let saved = &coverage["programs"][slot.to_string()]["saved_comparison"];
            unresolved |= saved["unresolved_slots"] != json!([]);
            existing |= saved["settings_matches"] != json!([]);
        }
        let qc = self.qc_plan(before, check, position, None)?;
        let (grid, _) = qc.simulate()?;
        let links = self.exercise_pairing(key, &grid, &stage.programs)?;
        let planned = qc.proposed_sequence(&selection, playlist, &links, order[0], via)?;
        let pair = self.h90_pair(playlist, policy, PairInput::Joint(stage))?;
        playlist.require_known_start()?;
        let mut review = json!({
            "format":"rigzen.rig-install-plan","version":1,"source_sha256":self.fingerprint,
            "experimental":true,"h90":pair.review(),"qc":planned,
            "qc_baseline_id":qc.report()["plan_id"],"coverage":coverage,
            "prior_matching_settings_observed":existing,"existing_settings_unresolved":unresolved,
            "allow_existing_sounds":allow_existing_sounds,
            "blocked_by_existing_sounds":(existing||unresolved)&& !allow_existing_sounds,
            "device_wide_absence_proven":false,"hardware_acceptance_passed":false,
            "actions":["recheck_qc","create_h90_load","create_h90_manual","recall_h90_load","recall_h90_manual",
                "check_installed_roles","install_qc","verify_qc_and_on_load_recall"],
            "direct_recalls":order.map(|slot|json!({"channel":1,"program_change":slot-1,"slot":slot})),
            "h90_saves":2,"qc_creates":1,"max_qc_selections":3,"overwrite":false,
            "manual_scene_change_included":false,"requires_pc_map_confirmation":true,
            "requires_clean_devices":true,"requires_muted_monitoring":true,
            "can_stop_after_partial_installation":true,"automatic_rollback":false,"automatic_retry":false,
            "deferred_checks":["device_assigned_program_ids","saved_and_working_readback",
                "models_and_entitlements","actual_vacant_grid_and_inserted_defaults"]
        });
        review["rig_id"] = digest(&serde_json::to_vec(&review)?).into();
        Ok(RigPlan {
            pair,
            start: selection.into_reviewed(),
            order,
            via,
            review,
        })
    }
}

impl RigPlan {
    pub fn review(&self) -> &Value {
        &self.review
    }

    pub fn check_confirmation(&self, approval: &RigConfirmation<'_>) -> Result<()> {
        ensure!(
            approval.rig_id == self.review["rig_id"]
                && approval.muted
                && approval.clean
                && approval.confirmed_pc_map,
            "combined review changed or clean state, muting or MIDI mapping unconfirmed"
        );
        ensure!(
            self.review["blocked_by_existing_sounds"] == false,
            "existing or unresolved sounds block this review"
        );
        Ok(())
    }

    pub fn deliver(
        self,
        approval: RigConfirmation<'_>,
        current: &Qc,
        create: impl FnOnce(Pair, &str) -> Result<PairReceipt>,
        mut recall: impl FnMut(u8, RecallPermit<'_>) -> Result<RecallObservation>,
    ) -> Result<CheckedPrograms> {
        self.check_confirmation(&approval)?;
        self.programs(true, current, create, |slot, p| {
            recall(slot, p.context("missing H90 recall permit")?)
        })
    }

    pub fn verify(
        self,
        current: &Qc,
        create: impl FnOnce(Pair) -> Result<PairReceipt>,
        mut recall: impl FnMut(u8) -> Result<RecallObservation>,
    ) -> Result<CheckedPrograms> {
        self.programs(
            false,
            current,
            |pair, _| create(pair),
            |slot, _| recall(slot),
        )
    }

    /// A later survey can establish what is selected after a missing
    /// observation. It cannot finish either device's original journal.
    pub fn inspect_recall(
        self,
        preflight: &Qc,
        survey: (&Qc, &Qc),
        check_pair: impl FnOnce(Pair) -> Result<PairReceipt>,
        previous: Option<&RecallObservation>,
        pending: &RecallObservation,
    ) -> Result<Value> {
        self.check_start(preflight)?;
        let (first, last) = survey;
        self.start.require_source(first)?;
        self.start.require_source(last)?;
        preflight.survey_positions(first)?;
        let qc = first.survey_positions(last)?;
        let pair = check_pair(self.pair)?;
        check_imports(&self.review, &pair)?;
        let id = self.review["rig_id"].as_str().context("missing rig ID")?;
        let mut report = pair.inspect_recall(id, previous, pending)?;
        report["qc"] = json!({"position":qc["position"],"scene":qc["scene"],
            "unchanged_directory_records":qc["matching_directory_records"],
            "original_working_grid_unchanged":true,"destination_still_vacant":true,
            "ordered_after_qc_preflight":true});
        Ok(report)
    }

    fn check_start(&self, current: &Qc) -> Result<()> {
        ensure!(
            self.review["blocked_by_existing_sounds"] == false,
            "ineligible installation"
        );
        self.start.require_source(current)
    }

    fn programs(
        self,
        execute: bool,
        current: &Qc,
        create: impl FnOnce(Pair, &str) -> Result<PairReceipt>,
        recall: impl FnMut(u8, Option<RecallPermit<'_>>) -> Result<RecallObservation>,
    ) -> Result<CheckedPrograms> {
        self.check_start(current)?;
        let pair_id = self.review["h90"]["pair_id"]
            .as_str()
            .context("missing H90 pair ID")?;
        let receipt = create(self.pair, pair_id)?;
        check_imports(&self.review, &receipt)?;
        let id = self.review["rig_id"].as_str().context("missing rig ID")?;
        let receipt = receipt.check_recalls(id, execute, recall)?;
        Ok(CheckedPrograms {
            receipt,
            order: self.order,
            review: self.review,
            via: self.via,
        })
    }
}

fn check_imports(review: &Value, receipt: &PairReceipt) -> Result<()> {
    ensure!(
        receipt.report()["pair_id"] == review["h90"]["pair_id"]
            && receipt.report()["source_sha256"] == review["source_sha256"]
            && receipt.report()["both_saved_checked"] == true,
        "unexpected H90 creation receipt"
    );
    Ok(())
}

impl CheckedPrograms {
    pub fn report(&self) -> &Value {
        self.receipt.report()
    }

    /// The final QC ID may depend on new device-assigned H90 identities.
    /// Check every reviewed action and bind those identities and both actual
    /// working observations before any QC switch.
    pub fn qc_sequence(&self, qc: &QcPlan, selection: &SelectionPlan) -> Result<Value> {
        qc.check_pair_receipt(&self.receipt)?;
        let sequence = qc.installation_sequence(selection, self.order[0], self.via)?;
        let mut fixed = sequence.clone();
        let map = fixed.as_object_mut().context("invalid QC sequence")?;
        for key in ["install_id", "installation_plan_id", "h90_reference"] {
            ensure!(
                map.remove(key).is_some_and(|v| v.is_string()),
                "missing QC evidence"
            );
        }
        ensure!(
            fixed == self.review["qc"],
            "QC installation differs from the combined review"
        );
        Ok(sequence)
    }
}
