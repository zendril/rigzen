//! Native QC CREATE from the selected catalog session only. Each transition
//! is journaled and guarded on an exclusive handle. Paired variation
//! selections release the QC between independent H90 checks. No upload,
//! overwrite, direct MIDI sends, automatic retry or attempted rollback.
mod plan;
mod reopened;
mod variation;
pub use reopened::{ReopenStep, read_reopened, update_reopened};
pub use variation::{
    VariationEvidence, VariationPlan, VariationRig, VariationStep, save_variation,
};
#[cfg(test)]
mod tests;

use super::{
    catalog::{inventory, output_state, unchanged},
    *,
};
use crate::qc::{
    AssetLibrary,
    sweep::{Isolation, Outputs},
    wire::{CreatedGrid, VacantGrid},
};
pub use plan::{CatalogSavePermit, CatalogSavePlan};
use serde_json::Value;

pub enum CatalogSaveStep<'a> {
    Before(&'a VacantGrid),
    CreateIntent,
    Created(&'a CreatedGrid),
    LeaveIntent,
    Away(&'a VacantGrid),
    ReturnIntent,
    Recalled(&'a CreatedGrid),
    Checks(&'a CatalogSaveChecks),
}

/// Captured on the same handle as the grid observations. The inventory
/// hashes bind fresh reads to the session's private, checked library.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogSaveChecks {
    outputs: [Outputs; 5],
    libraries: [Option<String>; 2],
}

pub struct CatalogSaveEvidence {
    pub before: VacantGrid,
    pub created: CreatedGrid,
    pub away: VacantGrid,
    pub recalled: CreatedGrid,
    pub checks: CatalogSaveChecks,
}

/// CREATE is single-shot. All observations after it are verification,
/// including the mandatory excursion to the original, clean vacant slot.
pub fn save_catalog_tone<T: Transport>(
    transport: &mut T,
    permit: CatalogSavePermit<'_>,
    mut journal: impl FnMut(CatalogSaveStep<'_>) -> Result<()>,
) -> Result<Value> {
    let plan = permit.0;
    connected(transport, |s, serial, start| {
        let catalog = s.catalog(serial)?;
        let outputs = output_state(s, plan.isolation)?;
        let library = inventory(s, serial, &catalog, plan.library.as_ref())?;
        let pos = plan.current.position();
        let via = plan.original.position();
        let before = s.vacant(serial, start, pos, catalog.clone())?;
        plan.before(&before)?;
        journal(CatalogSaveStep::Before(&before))?;

        journal(CatalogSaveStep::CreateIntent)?;
        let pointer = s.working_guard(serial, pos, &before)?;
        let first = unchanged(s, &outputs)?;
        s.id += 1;
        let request = save_request(s.id, &pointer.folder, pos, &plan.name)?;
        s.send(FILE, &request)?;
        s.await_created(&pointer, before.target_data().0)?;
        let created = s.created(serial, now_us()?, pos, catalog.clone())?;
        journal(CatalogSaveStep::Created(&created))?;
        plan.created(&before, &created)?;

        journal(CatalogSaveStep::LeaveIntent)?;
        let here = s.guard_buffer(serial, pos, 'A', false, created.target_data().0, |raw| {
            raw == created.working_grid()
        })?;
        let second = unchanged(s, &outputs)?;
        s.change_position(&here.folder, pos.into(), 0, false, via.into())?;
        let away = s.vacant(serial, now_us()?, via, catalog.clone())?;
        journal(CatalogSaveStep::Away(&away))?;
        plan.away(&created, &away)?;

        journal(CatalogSaveStep::ReturnIntent)?;
        let there = s.working_guard(serial, via, &away)?;
        let third = unchanged(s, &outputs)?;
        s.change_position(&there.folder, via.into(), 0, false, pos.into())?;
        let recalled = s.created(serial, now_us()?, pos, catalog)?;
        journal(CatalogSaveStep::Recalled(&recalled))?;
        let end_library = inventory(s, serial, recalled.target_data().1, plan.library.as_ref())?;
        if end_library.is_some() {
            s.guard_buffer(serial, pos, 'A', false, recalled.target_data().0, |raw| {
                raw == recalled.working_grid()
            })?;
        }
        let last = unchanged(s, &outputs)?;
        let checks = CatalogSaveChecks {
            outputs: [outputs, first, second, third, last],
            libraries: [library, end_library],
        };
        journal(CatalogSaveStep::Checks(&checks))?;
        plan.verify(&CatalogSaveEvidence {
            before,
            created,
            away,
            recalled,
            checks,
        })
    })
}
