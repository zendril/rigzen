//! No file, preset selection, MIDI or rollback commands. Only the message
//! for the next precomputed step may follow a matching fresh observation.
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
    fn working_guard(&mut self, serial: &str, permit: &WorkingPermit) -> Result<Position> {
        let current = permit.current();
        let pointer = self.selection()?;
        ensure!(
            pointer.0.index == Some(permit.position().into())
                && crate::qc::SCENES[pointer.1 as usize] == current.scene()
                && pointer.2 == current.dirty(),
            "QC working pointer or state changed before send"
        );
        ensure!(
            self.identity()? == serial,
            "QC identity changed before send"
        );
        ensure!(
            self.directory(&pointer.0.folder)? == current.target_data().0,
            "QC directory changed before send"
        );
        let grid: Grid = self.request(PRESET)?;
        ensure!(
            grid.preset == current.working_grid(),
            "QC working grid changed before send"
        );
        self.confirm_selection(&pointer)?;
        Ok(pointer.0)
    }

    fn wait_for_working(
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
        let before = session.vacant(serial, start, permit.position(), catalog.clone())?;
        permit.begin(before)?;
        journal(WorkingStep::Before(permit.current()))?;
        for number in 1..=permit.count() {
            let mut step = || -> Result<()> {
                journal(WorkingStep::Intent(number))?;
                let pointer = session.working_guard(serial, &permit)?;
                let old = permit.current();
                let next = permit.next_scene()?;
                session.id += 1;
                let (command, body) = permit.request(session.id)?;
                session.send(command, &body)?;
                // The QC can report an old buffer briefly. Only poll state.
                // No timeout or delayed reply ever reissues the update.
                std::thread::sleep(Duration::from_millis(90));
                session.wait_for_working(&pointer, old.scene(), next, old.dirty())?;
                let after =
                    session.vacant(serial, now_us()?, permit.position(), catalog.clone())?;
                journal(WorkingStep::Readback(number, &after))?;
                permit.accept(after)
            };
            step().with_context(|| format!("QC working step {number} of {}", permit.count()))?;
        }
        permit.completed_report()
    })
}
