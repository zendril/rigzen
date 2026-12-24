//! Join two independent save histories. A later manual observation must
//! start from the checked QC return and retain the final H90 playlist.
//! No file-only comparison can establish who changed a selection.
use super::{Definition, Qc, QcPlan};
use crate::{
    digest,
    h90::install::{PairReceipt, Playlist},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

pub struct ManualAnchor {
    start: Qc,
    saved: Playlist,
    fingerprint: String,
    load: u8,
    manual: u8,
    scene: char,
    review: Value,
}

pub struct ManualPhase {
    anchor: ManualAnchor,
    last: Qc,
    report: Value,
}

fn number(v: &Value) -> Result<u8> {
    Ok(u8::try_from(v.as_u64().context("missing H90 slot")?)?)
}

impl QcPlan {
    pub fn check_pair_receipt(&self, receipt: &PairReceipt) -> Result<()> {
        let checked = receipt.report();
        let installed = &self.review["installed_h90"];
        ensure!(
            checked["both_saved_checked"] == true
                && checked["active_programs_checked"] == true
                && checked["source_sha256"] == self.review["source_sha256"]
                && checked["final_target_sha256"] == installed["final_target_sha256"],
            "QC and H90 histories refer to different sources or saved playlists"
        );
        for (i, role) in ["on_preset_load", "manual"].into_iter().enumerate() {
            let slot = number(&installed["pairings"][role]["slot"])?;
            let active = &checked["program_observations"][role];
            ensure!(
                checked["import_order"][i] == slot
                    && active["slot"] == slot
                    && active["observation_sha256"]
                        == installed["programs"][slot.to_string()]["observation_sha256"],
                "H90 working evidence differs for {role}"
            );
        }
        Ok(())
    }

    /// Compare an optional user-supplied native file strictly. Its source
    /// cannot be inferred from its contents, even if it exactly matches.
    pub fn compare_stored_candidate(&self, file: &[u8]) -> Result<Value> {
        let supplied = Definition::read(file)?;
        ensure!(
            supplied.encode()? == self.target.encode()?,
            "QC candidate file differs from the reviewed source"
        );
        Ok(json!({"settings_match":true,"sha256":digest(file),
            "independent_origin_verified":false,"saved_state_proven":false}))
    }

    pub fn manual_anchor(
        &self,
        returned: Qc,
        saved: &Playlist,
        observed: &Playlist,
    ) -> Result<ManualAnchor> {
        let roles = &self.review["installed_h90"]["pairings"];
        let first = &roles["on_preset_load"];
        let other = &roles["manual"];
        let load = number(&first["slot"])?;
        let manual = number(&other["slot"])?;
        let scene: char = serde_json::from_value(other["scene"].clone())?;
        ensure!(
            load != manual
                && scene != self.target.default_scene
                && self.target.default_scene == 'A'
                && first["scene"] == "A"
                && self.review["can_stage"] == true,
            "manual check needs a different scene and a separate H90 program"
        );
        self.later
            .check_created(&returned, self.position, &self.target.name, 'A')?;
        let (position, name, _) = returned.clean_local_position()?;
        let grid = returned.working_grid()?;
        ensure!(
            Definition::read(grid)?.encode()? == self.target.encode()?,
            "recalled QC working grid differs from the reviewed source"
        );
        let fingerprint = self.review["installed_h90"]["final_target_sha256"]
            .as_str()
            .context("missing saved playlist binding")?
            .to_string();
        let pedal = saved.check_selection(&fingerprint, observed, Some(load))?;
        let mut review = json!({"format":"rigzen.manual-pair-review","version":1,
            "qc_plan_id":self.review["plan_id"],"source_sha256":self.review["source_sha256"],
            "position":position,"name":name,"returned_working_sha256":digest(grid),
            "returned_qc_sha256":returned.observation_id(),"saved_playlist_sha256":fingerprint,
            "returned_h90":pedal,"on_load":first,"manual_scene":scene,"manual_slot":manual,
            "reads_per_phase":["qc","h90","qc"],"program_before_manual_selection":load,
            "device_writes":false,"automatic_recall":false,"hardware_acceptance_passed":false});
        review["check_id"] = digest(&serde_json::to_vec(&review)?).into();
        Ok(ManualAnchor {
            start: returned,
            saved: saved.clone(),
            fingerprint,
            load,
            manual,
            scene,
            review,
        })
    }
}

impl ManualAnchor {
    pub(crate) fn returned_qc(&self) -> &Qc {
        &self.start
    }

    pub fn review(&self) -> &Value {
        &self.review
    }

    fn bracket(
        &self,
        from: &Qc,
        before: &Qc,
        active: &Playlist,
        after: &Qc,
        slot: u8,
    ) -> Result<Value> {
        let start = from.scene_successor(before, self.scene)?;
        let pedal = self
            .saved
            .check_selection(&self.fingerprint, active, Some(slot))?;
        let end = before.scene_successor(after, self.scene)?;
        Ok(json!({"start":start,"h90":pedal,"end":end,"scene":self.scene,"slot":slot}))
    }

    pub fn check_first(&self, now: &Qc) -> Result<()> {
        self.start.scene_successor(now, self.scene).map(|_| ())
    }

    /// Observe the alternate scene with the original H90 load role still active.
    pub fn before(self, start: &Qc, active: &Playlist, end: Qc) -> Result<ManualPhase> {
        let report = self.bracket(&self.start, start, active, &end, self.load)?;
        Ok(ManualPhase {
            anchor: self,
            last: end,
            report,
        })
    }
}

impl ManualPhase {
    pub fn report(&self) -> &Value {
        &self.report
    }
    pub fn check_first(&self, now: &Qc) -> Result<()> {
        self.last
            .scene_successor(now, self.anchor.scene)
            .map(|_| ())
    }

    /// Require two further, later QC observations around the second program.
    pub fn after(self, start: &Qc, active: &Playlist, end: &Qc) -> Result<Value> {
        let a = self.anchor;
        let checked = a.bracket(&self.last, start, active, end, a.manual)?;
        Ok(json!({"format":"rigzen.manual-pair-check","version":1,
            "check_id":a.review["check_id"],"before":self.report,"after":checked,
            "observed_program_change_on_same_scene":true,
            "playlist_unchanged":true,"all_qc_directory_records_unchanged":true,
            "capture_order_on_h90_proven":false,"selection_cause_proven":false,
            "independent_saved_bytes_verified":false,"hardware_acceptance_passed":false}))
    }
}
