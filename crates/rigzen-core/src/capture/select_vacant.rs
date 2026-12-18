//! Select from an independently checked, clean, empty working buffer.
//! This permit has no saved source identity and cannot discard a trial.
use super::Qc;
use crate::{
    digest,
    qc::{
        source::{install::blank_review, repository::Repository},
        wire::VacantGrid,
    },
};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Serialize)]
struct Review {
    operation: &'static str,
    before_observation: String,
    check_observation: String,
    source: u8,
    source_scene: char,
    source_working_sha256: String,
    setlist_name: String,
    position: u8,
    expected_name: Option<String>,
    vacant: bool,
    muted_required: bool,
    can_trigger_preset_midi: bool,
    sends_save: bool,
    sends_grid_edit: bool,
    automatic_return: bool,
}

#[derive(Serialize)]
pub struct VacantSelectionPlan {
    selection_id: String,
    review: Review,
    #[serde(skip)]
    check: VacantGrid,
}

pub struct VacantSelectionPermit(VacantSelectionPlan);

fn blank(grid: &VacantGrid) -> Result<Value> {
    let report = blank_review(grid, grid.report(false)?);
    ensure!(
        grid.working_title()?.is_empty()
            && report["structural_checks_passed"] == true
            && report["occupied_working_cells"] == 0
            && report["nonempty_midi_records"] == 0
            && report["stomp_mappings"] == 0,
        "selection requires a clean, empty, untitled QC grid on scene A with a blank local record"
    );
    Ok(report)
}

fn unchanged(a: &VacantGrid, b: &VacantGrid) -> Result<()> {
    blank(a)?;
    blank(b)?;
    ensure!(
        a.observed_us() < b.observed_us()
            && a.device() == b.device()
            && a.position() == b.position()
            && a.working_grid() == b.working_grid()
            && a.target_data().0 == b.target_data().0,
        "expected a later observation of the same vacant position, device, directory and working grid"
    );
    ensure!(
        Repository::read(a.target_data().1)
            .compare(&Repository::read(b.target_data().1))
            .compatible,
        "QC catalog changed before selection"
    );
    Ok(())
}

impl VacantGrid {
    pub fn plan_selection(
        &self,
        check: Self,
        position: u8,
        name: Option<&str>,
    ) -> Result<VacantSelectionPlan> {
        unchanged(self, &check)?;
        ensure!(self.position() != position, "already on requested position");
        // The entire raw local setlist is identical in both observations.
        let setlist_name = match name {
            Some(name) => check.review_destination(position, name)?,
            None => check.review_vacant_destination(position)?,
        };
        let review = Review {
            operation: "qc_select_from_vacant_v1",
            before_observation: digest(&serde_json::to_vec(&self.report(true)?)?),
            check_observation: digest(&serde_json::to_vec(&check.report(true)?)?),
            source: self.position(),
            source_scene: self.scene(),
            source_working_sha256: digest(self.working_grid()),
            setlist_name,
            position,
            expected_name: name.map(str::to_owned),
            vacant: name.is_none(),
            muted_required: true,
            can_trigger_preset_midi: true,
            sends_save: false,
            sends_grid_edit: false,
            automatic_return: false,
        };
        Ok(VacantSelectionPlan {
            selection_id: digest(&serde_json::to_vec(&review)?),
            review,
            check,
        })
    }
}

impl VacantSelectionPlan {
    pub fn authorize(self, id: &str) -> Result<VacantSelectionPermit> {
        ensure!(
            self.selection_id == id,
            "selection ID mismatch, preview the exact inputs again"
        );
        Ok(VacantSelectionPermit(self))
    }
}

impl VacantSelectionPermit {
    pub fn record(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec_pretty(&self.0)?)
    }
    pub(crate) fn from(&self) -> u8 {
        self.0.review.source
    }
    pub(crate) fn to(&self) -> u8 {
        self.0.review.position
    }
    pub fn vacant(&self) -> bool {
        self.0.review.vacant
    }
    pub(crate) fn require_source(&self, before: &VacantGrid) -> Result<()> {
        unchanged(&self.0.check, before)
    }
    fn result(&self, observed: Value) -> Value {
        json!({"selection_id":self.0.selection_id,"source":self.from(),"position":self.to(),
            "position_verified":true,"all_directory_records_unchanged":256,
            "observed":observed,"save_sent":false,"grid_edit_sent":false,
            "saved_bytes_verified":false,"automatic_retry":false,"automatic_return":false,
            "edit_authorized":false})
    }
    pub fn verify_vacant(&self, before: &VacantGrid, after: &VacantGrid) -> Result<Value> {
        ensure!(self.vacant(), "expected a named target");
        self.require_source(before)?;
        // Before and after must share the same session's exact catalog.
        ensure!(
            after.position() == self.to()
                && after.observed_us() > before.observed_us()
                && after.device() == before.device()
                && after.target_data() == before.target_data(),
            "wrong vacant selection or device, directory or session catalog changed"
        );
        Ok(self.result(blank(after)?))
    }
    pub fn verify_named(&self, before: &VacantGrid, after: &Qc) -> Result<Value> {
        let expected = self
            .0
            .review
            .expected_name
            .as_deref()
            .context("expected a vacant target")?;
        self.require_source(before)?;
        let (position, name, scene) = after.clean_local_position()?;
        let binding = after.state.binding.as_ref().context("missing QC binding")?;
        let target = after
            .target
            .as_ref()
            .context("expected QC target readback")?;
        ensure!(
            position == self.to()
                && name == expected
                && binding.observed_us > before.observed_us()
                && binding.device == before.device()
                && binding.records.len() == 256
                && before.target_data().0 == target.listing
                && Repository::read(before.target_data().1)
                    .compare(&target.catalog)
                    .bytes_match,
            "wrong named selection or device, directory or session catalog changed"
        );
        Ok(
            self.result(json!({"name":name,"active_scene":scene,"dirty":false,
            "working_sha256":after.grid_sha256})),
        )
    }
}
