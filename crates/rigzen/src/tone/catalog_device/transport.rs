//! The exclusive handle is held across preflight, write and readback.
//! The lock for the private session spans all phases and confirmations.
use super::*;
use crate::live;
use rigzen_core::{
    qc::wire::{self, CatalogDiscardPermit, WorkingStep},
    tone::catalog_session::{Permit, SelectionPermit},
};

pub(super) fn observe(
    position: Option<u8>,
    isolation: Isolation,
    catalog: &Catalog,
) -> Result<VacantGrid> {
    ensure!(cfg!(windows), "live catalog tones require Windows");
    live::exclusive_session(|q| wire::read_catalog_grid(q, position, isolation, catalog.library()))
}

fn step(dir: &Path, event: WorkingStep<'_>) -> Result<()> {
    let step = |n| dir.join(format!("step-{n:03}"));
    match event {
        WorkingStep::Before(grid) => live::save_vacant(grid, &dir.join("before")),
        WorkingStep::Intent(n) => {
            stage::create(&step(n))?;
            live::record_intent(&step(n))
        }
        WorkingStep::Readback(n, grid) => live::save_vacant(grid, &step(n).join("after")),
    }
}

// The same journal layout handles the two single-position transitions and
// multi-step settings. The caller must replay each phase before advancing.
fn begin(dir: &Path, record: &[u8]) -> Result<()> {
    ensure!(cfg!(windows), "live catalog tones require Windows");
    stage::create(dir)?;
    write_checked(dir, "build.json", record)
}

fn finish(dir: &Path, result: Result<Value>) -> Result<()> {
    let result = result.context("QC catalog operation stopped. Preserve the grid and journal. Never repeat an uncertain write")?;
    write_checked(dir, "result.json", &serde_json::to_vec_pretty(&result)?)
        .context("QC operation observed but receipt failed. Do not resend")
}

pub(super) fn select(dir: &Path, permit: SelectionPermit, isolation: Isolation) -> Result<()> {
    begin(dir, &permit.record()?)?;
    finish(
        dir,
        live::exclusive_session(move |q| {
            wire::select_catalog_position(q, permit, isolation, |e| step(dir, e))
        }),
    )
}

pub(super) fn build(dir: &Path, permit: Permit, isolation: Isolation) -> Result<()> {
    begin(dir, &permit.record()?)?;
    finish(
        dir,
        live::exclusive_session(move |q| {
            wire::build_catalog(q, permit, isolation, |e| step(dir, e))
        }),
    )
}

pub(super) fn discard(dir: &Path, permit: CatalogDiscardPermit, review: &[u8]) -> Result<()> {
    begin(dir, review)?;
    finish(
        dir,
        live::exclusive_session(move |q| wire::discard_catalog(q, permit, |e| step(dir, e))),
    )
}
