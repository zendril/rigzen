//! Only the connected catalog planner can authorize these operations. Keep
//! the QC open exclusively from the fresh preflight through final readback.
//! Every write has an intent, an exact guard and an independent observation.
use super::*;
use crate::{
    qc::{
        AssetLibrary,
        sweep::{Isolation, Outputs},
        wire::{GRID, SCENE, SCENE_LABEL, VacantGrid},
    },
    tone::catalog_session::{Permit, SelectionPermit},
};
use serde_json::Value;

mod discard;
pub use discard::{CatalogDiscard, CatalogDiscardPermit};

pub(super) fn output_state<T: Transport>(
    s: &mut Session<'_, T>,
    isolation: Isolation,
) -> Result<Outputs> {
    ensure!(
        isolation.h90_slot.is_none(),
        "catalog tones cannot select external devices"
    );
    let outputs = s.outputs()?;
    outputs.guard(isolation)?;
    Ok(outputs)
}

pub(super) fn unchanged<T: Transport>(
    s: &mut Session<'_, T>,
    expected: &Outputs,
) -> Result<Outputs> {
    let actual = s.outputs()?;
    ensure!(
        actual == *expected,
        "QC output state changed during catalog operation"
    );
    Ok(actual)
}

pub(super) fn inventory<T: Transport>(
    s: &mut Session<'_, T>,
    serial: &str,
    raw: &[u8],
    library: Option<&AssetLibrary>,
) -> Result<Option<String>> {
    if let Some(library) = library {
        let catalog = crate::qc::Catalog::from_target(raw)?;
        let current = s.checked_library(serial, catalog.draft_sha())?;
        ensure!(
            library == &current,
            "the installed QC capture or IR inventory differs from the reviewed library"
        );
        return Ok(Some(current.sha256));
    }
    Ok(None)
}

/// Read a stable blank or working trial. Omitting the position is for
/// finding the current source before reviewing any selection.
pub fn read_catalog_grid(
    transport: &mut impl Transport,
    expected: Option<u8>,
    isolation: Isolation,
    library: Option<&AssetLibrary>,
) -> Result<VacantGrid> {
    connected(transport, |s, serial, start| {
        let raw = s.catalog(serial)?;
        let outputs = output_state(s, isolation)?;
        let position = match expected {
            Some(n) => n,
            None => s
                .selection()?
                .0
                .index
                .context("missing QC position")?
                .try_into()?,
        };
        inventory(s, serial, &raw, library)?;
        let current = s.vacant(serial, start, position, raw)?;
        unchanged(s, &outputs)?;
        Ok(current)
    })
}

/// Each phase moves the pointer once. The return permit requires the
/// exact previously verified trial and its original empty source.
enum Move<'a> {
    Start(&'a mut SelectionPermit),
    Return(&'a CatalogDiscardPermit),
}

fn change_blank<T: Transport>(
    transport: &mut T,
    movement: Move<'_>,
    isolation: Isolation,
    mut journal: impl FnMut(WorkingStep<'_>) -> Result<()>,
) -> Result<Value> {
    connected(transport, |s, serial, start| {
        let raw = s.catalog(serial)?;
        let outputs = output_state(s, isolation)?;
        let (from, to, dirty, library) = match &movement {
            Move::Start(p) => (p.source_position(), p.position(), false, p.library()),
            Move::Return(p) => (p.from(), p.to(), true, p.library()),
        };
        inventory(s, serial, &raw, library)?;
        let fresh = s.vacant(serial, start, from, raw.clone())?;
        directory::vacant(fresh.target_data().0, to)?;
        ensure!(
            from != to && fresh.dirty() == dirty && fresh.scene() == 'A',
            "expected Scene A on the reviewed source before selection"
        );
        let switch = |before: &VacantGrid| -> Result<VacantGrid> {
            journal(WorkingStep::Before(before))?;
            journal(WorkingStep::Intent(1))?;
            let pointer = s.working_guard(serial, from, before)?;
            unchanged(s, &outputs)?;
            s.change_position(&pointer.folder, from.into(), 0, dirty, to.into())?;
            let after = s.vacant(serial, now_us()?, to, raw)?;
            journal(WorkingStep::Readback(1, &after))?;
            unchanged(s, &outputs)?;
            Ok(after)
        };
        match movement {
            Move::Start(p) => {
                p.begin(fresh)?;
                p.verify(&switch(p.current())?)
            }
            Move::Return(p) => {
                p.require_trial(&fresh)?;
                p.verify(&fresh, &switch(&fresh)?)
            }
        }
    })
}

pub fn select_catalog_position(
    transport: &mut impl Transport,
    mut permit: SelectionPermit,
    isolation: Isolation,
    journal: impl FnMut(WorkingStep<'_>) -> Result<()>,
) -> Result<Value> {
    change_blank(transport, Move::Start(&mut permit), isolation, journal)
}

pub fn discard_catalog(
    transport: &mut impl Transport,
    permit: CatalogDiscardPermit,
    journal: impl FnMut(WorkingStep<'_>) -> Result<()>,
) -> Result<Value> {
    change_blank(
        transport,
        Move::Return(&permit),
        permit.isolation(),
        journal,
    )
}

pub fn build_catalog(
    transport: &mut impl Transport,
    mut permit: Permit,
    isolation: Isolation,
    mut journal: impl FnMut(WorkingStep<'_>) -> Result<()>,
) -> Result<Value> {
    connected(transport, |s, serial, start| {
        let raw = s.catalog(serial)?;
        let outputs = output_state(s, isolation)?;
        inventory(s, serial, &raw, permit.library())?;
        let pos = permit.position();
        let count = permit.count();
        ensure!(count > 0, "no-op catalog updates need no build");
        permit.begin(s.vacant(serial, start, pos, raw.clone())?)?;
        journal(WorkingStep::Before(permit.current()))?;
        for n in 1..=count {
            let mut step = || -> Result<()> {
                let old = permit.current();
                let next = permit.next_scene()?;
                journal(WorkingStep::Intent(n))?;
                let pointer = s.working_guard(serial, pos, old)?;
                unchanged(s, &outputs)?;
                s.id += 1;
                let (command, data) = permit.request(s.id)?;
                ensure!(
                    matches!(
                        command,
                        GRID | SCENE | SCENE_LABEL | crate::qc::wire::catalog_structure::GRID_MOVE
                    ),
                    "unexpected command for QC catalog settings"
                );
                s.send(command, &data)?;
                // Poll state only. A slow response can never resend a command.
                std::thread::sleep(Duration::from_millis(90));
                s.wait_for_working(&pointer, old.scene(), next, old.dirty())?;
                let after = s.vacant(serial, now_us()?, pos, raw.clone())?;
                journal(WorkingStep::Readback(n, &after))?;
                unchanged(s, &outputs)?;
                permit.accept(after)
            };
            step().with_context(|| format!("QC catalog step {n} of {count}"))?;
        }
        permit.completed_report()
    })
}
