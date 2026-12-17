//! The only selection that intentionally leaves an unsaved trial. Its permit
//! cannot be used for an ordinary selection, a save, an edit or a copy.
use super::Qc;
use crate::{
    digest,
    qc::{source::repository::Repository, wire::VacantGrid},
};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Serialize)]
struct Review {
    operation: &'static str,
    trial_observation: String,
    check_observation: String,
    setlist: String,
    source: u8,
    source_scene: char,
    source_working_sha256: String,
    source_directory_sha256: String,
    position: u8,
    expected_name: String,
    discards_unsaved_changes: bool,
    can_trigger_preset_midi: bool,
    sends_save: bool,
    sends_grid_edit: bool,
}

#[derive(Serialize)]
pub struct DiscardPlan {
    discard_id: String,
    review: Review,
    #[serde(skip)]
    check: VacantGrid,
}

pub struct DiscardPermit(DiscardPlan);

fn unchanged(a: &VacantGrid, b: &VacantGrid) -> Result<()> {
    ensure!(
        a.dirty()
            && b.dirty()
            && a.working_title()?.is_empty()
            && a.observed_us() < b.observed_us()
            && a.device() == b.device()
            && a.position() == b.position()
            && a.scene() == b.scene()
            && a.working_grid() == b.working_grid()
            && a.target_data().0 == b.target_data().0,
        "expected later evidence of the same unnamed, unsaved trial, device, scene and directory"
    );
    ensure!(
        Repository::read(a.target_data().1)
            .compare(&Repository::read(b.target_data().1))
            .compatible,
        "QC catalog changed before discard"
    );
    Ok(())
}

impl VacantGrid {
    /// Bind the exact working bytes selected for loss to an independent
    /// later check, the full directory and a specific named destination.
    pub fn plan_discard(&self, check: Self, position: u8, name: &str) -> Result<DiscardPlan> {
        unchanged(self, &check)?;
        let trial = self.report(true)?;
        ensure!(
            trial["occupied_working_cells"]
                .as_u64()
                .is_some_and(|n| n > 0),
            "expected a populated trial"
        );
        let review = Review {
            operation: "qc_discard_unnamed_trial_v1",
            trial_observation: digest(&serde_json::to_vec(&trial)?),
            check_observation: digest(&serde_json::to_vec(&check.report(true)?)?),
            setlist: check.review_destination(position, name)?,
            source: self.position(),
            source_scene: self.scene(),
            source_working_sha256: digest(self.working_grid()),
            source_directory_sha256: digest(self.target_data().0),
            position,
            expected_name: name.to_owned(),
            discards_unsaved_changes: true,
            can_trigger_preset_midi: true,
            sends_save: false,
            sends_grid_edit: false,
        };
        Ok(DiscardPlan {
            discard_id: digest(&serde_json::to_vec(&review)?),
            review,
            check,
        })
    }
}

impl DiscardPlan {
    pub fn authorize(self, id: &str) -> Result<DiscardPermit> {
        ensure!(id == self.discard_id, "discard ID mismatch");
        Ok(DiscardPermit(self))
    }
}

impl DiscardPermit {
    pub fn record(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec_pretty(&self.0)?)
    }
    pub(crate) fn from(&self) -> u8 {
        self.0.review.source
    }
    pub(crate) fn to(&self) -> u8 {
        self.0.review.position
    }
    pub(crate) fn require_trial(&self, current: &VacantGrid) -> Result<()> {
        unchanged(&self.0.check, current)
    }

    pub fn verify(&self, before: &VacantGrid, after: &Qc) -> Result<Value> {
        self.require_trial(before)?;
        let (position, name, scene) = after.clean_local_position()?;
        let binding = after.state.binding.as_ref().context("missing QC binding")?;
        let target = after
            .target
            .as_ref()
            .context("expected QC target readback")?;
        ensure!(
            position == self.to()
                && name == self.0.review.expected_name
                && binding.observed_us > before.observed_us()
                && binding.device == before.device()
                && binding.records.len() == 256
                && before.target_data().0 == target.listing
                && Repository::read(before.target_data().1)
                    .compare(&target.catalog)
                    .compatible,
            "wrong selection or device, directory or catalog changed after discard"
        );
        Ok(
            json!({"discard_id": self.0.discard_id,"source":self.from(),"position":position,
            "position_verified":true,"observed":{"name":name,"active_scene":scene,"dirty":false,
            "working_sha256":after.grid_sha256},"all_directory_records_unchanged":256,
            "save_sent":false,"grid_edit_sent":false,"automatic_retry":false,
            "saved_bytes_verified":false,"edit_authorized":false}),
        )
    }
}
