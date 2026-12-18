//! Only a reviewed volatile setting may follow a fresh matching observation.
//! No preset selection, file creation, MIDI event, retry or rollback.
use super::*;
#[cfg(test)]
mod tests;
use crate::qc::wire::{VacantGrid, WorkingPermit};

pub enum WorkingStep<'a> {
    Before(&'a VacantGrid),
    Intent(usize),
    Readback(usize, &'a VacantGrid),
}

impl<T: Transport> Session<'_, T> {
    pub(super) fn working_guard(
        &mut self,
        serial: &str,
        position: u8,
        current: &VacantGrid,
    ) -> Result<Position> {
        self.guard_buffer(
            serial,
            position,
            current.scene(),
            current.dirty(),
            current.target_data().0,
            |bytes| bytes == current.working_grid(),
        )
    }
    pub(super) fn guard_buffer(
        &mut self,
        serial: &str,
        position: u8,
        scene: char,
        dirty: bool,
        directory: &[u8],
        matches: impl FnOnce(&[u8]) -> bool,
    ) -> Result<Position> {
        let pointer = self.selection()?;
        ensure!(
            pointer.0.index == Some(position.into())
                && crate::qc::SCENES[pointer.1 as usize] == scene
                && pointer.2 == dirty,
            "QC working pointer or state changed before send"
        );
        ensure!(
            self.identity()? == serial,
            "QC identity changed before send"
        );
        ensure!(
            self.directory(&pointer.0.folder)? == directory,
            "QC directory changed before send"
        );
        let grid: Grid = self.request(PRESET)?;
        ensure!(matches(&grid.preset), "QC working grid changed before send");
        self.confirm_selection(&pointer)?;
        Ok(pointer.0)
    }

    pub(super) fn wait_for_working(
        &mut self,
        pointer: &Position,
        previous: char,
        next: char,
        dirty: bool,
    ) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let (p, scene, changed) = self.selection()?;
            let active = crate::qc::SCENES[scene as usize];
            ensure!(
                &p == pointer && (active == previous || active == next) && (!dirty || changed),
                "QC working selection or dirty flag changed during update"
            );
            if (active == next && changed) || Instant::now() >= deadline {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(55));
        }
    }
}

pub fn build_working<T: Transport>(
    transport: &mut T,
    mut permit: WorkingPermit,
    mut journal: impl FnMut(WorkingStep<'_>) -> Result<()>,
) -> Result<serde_json::Value> {
    connected(transport, |session, serial, start| {
        let catalog = session.catalog(serial)?;
        let before = session.trial(serial, start, permit.position(), catalog.clone())?;
        permit.begin(before)?;
        journal(WorkingStep::Before(permit.current()))?;
        for number in 1..=permit.count() {
            let mut step = || -> Result<()> {
                journal(WorkingStep::Intent(number))?;
                let old = permit.current();
                let pointer = session.guard_buffer(
                    serial,
                    permit.position(),
                    old.scene(),
                    old.dirty(),
                    old.target_data().0,
                    |bytes| crate::qc::wire::latch::same(old.working_grid(), bytes),
                )?;
                let next = permit.next_scene()?;
                session.id += 1;
                let (command, body) = permit.request(session.id)?;
                session.send(command, &body)?;
                // The QC can report an old buffer briefly. Only poll state.
                // No timeout or delayed reply ever reissues the update.
                std::thread::sleep(Duration::from_millis(90));
                session.wait_for_working(&pointer, old.scene(), next, old.dirty())?;
                let after = session.trial(serial, now_us()?, permit.position(), catalog.clone())?;
                journal(WorkingStep::Readback(number, &after))?;
                permit.accept(after)
            };
            step().with_context(|| format!("QC working step {number} of {}", permit.count()))?;
        }
        permit.completed_report()
    })
}
