//! The one operation which can intentionally leave a dirty catalog grid.
//! Require the last independently verified revision, the same definition
//! and its exact original clean blank. Never issue CREATE or select a name.
use super::*;
use crate::{
    digest,
    qc::source::{install::blank_review, repository::Repository},
    tone::{Draft, catalog_session},
};
use serde_json::json;

pub struct CatalogDiscard {
    baseline: VacantGrid,
    trial: VacantGrid,
    library: Option<AssetLibrary>,
    isolation: Isolation,
    review: Value,
}

pub struct CatalogDiscardPermit(CatalogDiscard);

fn same_context(prior: &VacantGrid, later: &VacantGrid) -> Result<()> {
    ensure!(
        prior.observed_us() < later.observed_us(),
        "QC discard observations are out of order"
    );
    ensure!(
        prior.device() == later.device(),
        "QC discard device changed"
    );
    ensure!(
        prior.target_data().0 == later.target_data().0,
        "QC discard directory changed"
    );
    let comparison =
        Repository::read(prior.target_data().1).compare(&Repository::read(later.target_data().1));
    ensure!(
        comparison.compatible,
        "QC discard catalog check failed ({}, {} of {} model blobs changed)",
        comparison.report["comparison"],
        comparison.report["changed_blob_count"],
        comparison.report["nonempty_blob_count"]
    );
    Ok(())
}

fn exact(expected: &VacantGrid, current: &VacantGrid) -> Result<()> {
    same_context(expected, current)?;
    ensure!(
        current.position() == expected.position()
            && current.scene() == expected.scene()
            && current.dirty() == expected.dirty()
            && current.working_grid() == expected.working_grid(),
        "QC position, scene, unsaved flag or grid differs from the reviewed catalog session"
    );
    Ok(())
}

impl CatalogDiscard {
    pub fn new(
        session: catalog_session::Session,
        draft: &Draft,
        isolation: Isolation,
    ) -> Result<Self> {
        Self::plan(session, draft, isolation, None)
    }

    pub(in crate::qc) fn plan(
        session: catalog_session::Session,
        draft: &Draft,
        isolation: Isolation,
        discard_checks: Option<[String; 3]>,
    ) -> Result<Self> {
        // The same exact-definition and manual-edit checks as persistence
        // apply before we can propose losing any unsaved settings.
        let (baseline, trial, _, library) = session.into_discard(draft)?;
        let definition = draft.id()?;
        ensure!(isolation.h90_slot.is_none(), "no H90 in a catalog discard");
        same_context(&baseline, &trial)?;
        let blank = blank_review(&baseline, baseline.report(false)?);
        let report = trial.report(false)?;
        ensure!(
            baseline.position() != trial.position()
                && blank["structural_checks_passed"] == true
                && blank["occupied_working_cells"] == 0
                && blank["nonempty_midi_records"] == 0
                && blank["stomp_mappings"] == 0
                && !baseline.dirty()
                && baseline.scene() == 'A'
                && trial.dirty()
                && trial.scene() == 'A'
                && trial.working_title()?.is_empty()
                && report["occupied_working_cells"]
                    .as_u64()
                    .is_some_and(|n| n > 0)
                && report["nonempty_midi_records"] == 0
                && report["stomp_mappings"] == 0,
            "expected a verified unsaved catalog trial and its distinct, clean original blank"
        );
        directory::vacant(trial.target_data().0, baseline.position())?;
        let mut review = json!({
            "format":"rigzen.tone.catalog.discard", "version":1,
            "definition_id":definition, "source":trial.position(), "position":baseline.position(),
            "source_working_sha256":digest(trial.working_grid()),
            "original_blank_sha256":digest(baseline.working_grid()),
            "isolation":isolation, "discards_unsaved_changes":true,
            "requires_exact_working_grid":true, "selection_requests":1,
            "sends_save":false,"sends_grid_edit":false,"automatic_retry":false,
        });
        if let Some(checks) = discard_checks {
            review["discard_observations_sha256"] = json!(checks);
        }
        let id = digest(&serde_json::to_vec(&(
            &review,
            baseline.report(true)?,
            trial.report(true)?,
            library.as_ref().map(|l| &l.sha256),
        ))?);
        review["discard_id"] = id.into();
        Ok(Self {
            baseline,
            trial,
            library,
            isolation,
            review,
        })
    }

    pub fn review(&self) -> &Value {
        &self.review
    }

    pub fn authorize(self, id: &str) -> Result<CatalogDiscardPermit> {
        ensure!(
            self.review["discard_id"] == id,
            "review this exact catalog discard before leaving the trial"
        );
        Ok(CatalogDiscardPermit(self))
    }
}

impl CatalogDiscardPermit {
    pub(super) fn from(&self) -> u8 {
        self.0.trial.position()
    }
    pub(super) fn to(&self) -> u8 {
        self.0.baseline.position()
    }
    pub(super) fn library(&self) -> Option<&AssetLibrary> {
        self.0.library.as_ref()
    }
    pub(super) fn isolation(&self) -> Isolation {
        self.0.isolation
    }
    pub(super) fn require_trial(&self, current: &VacantGrid) -> Result<()> {
        exact(&self.0.trial, current)
    }

    pub fn verify(&self, before: &VacantGrid, after: &VacantGrid) -> Result<Value> {
        self.require_trial(before)?;
        same_context(before, after)?;
        exact(&self.0.baseline, after)?;
        Ok(json!({
            "format":"rigzen.tone.catalog.discard.result", "version":1,
            "discard_id":self.0.review["discard_id"], "source":self.from(), "position":self.to(),
            "discarded":true, "returned_to_original_blank":true, "dirty":false, "scene":"A",
            "saved":false, "selection_requests":1, "all_directory_records_unchanged":256,
            "saved_bytes_verified":false, "automatic_retry":false,
        }))
    }
}
