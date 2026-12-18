//! One native save of the currently selected, unnamed dirty grid. Never
//! upload the projection and never repeat CREATE after uncertain delivery.
use super::*;
use crate::qc::wire::{SavePermit, VacantGrid};
use serde_json::Value;

pub enum SaveStep<'a> {
    Before(&'a VacantGrid),
    Intent,
    After(&'a super::super::CreatedGrid),
}

impl<T: Transport> Session<'_, T> {
    pub(super) fn await_created(&mut self, original: &Position, old: &[u8]) -> Result<()> {
        let end = Instant::now() + Duration::from_secs(4);
        loop {
            let (at, scene, dirty) = self.selection()?;
            ensure!(
                &at == original && scene == 0,
                "QC selection changed after CREATE"
            );
            if !dirty && self.directory(&at.folder)? != old {
                return Ok(());
            }
            ensure!(
                Instant::now() < end,
                "no clean named QC position observed after CREATE"
            );
            std::thread::sleep(Duration::from_millis(60));
        }
    }
}

pub fn save_working<T: Transport>(
    transport: &mut T,
    permit: &SavePermit<'_>,
    mut journal: impl FnMut(SaveStep<'_>) -> Result<()>,
) -> Result<Value> {
    connected(transport, |session, serial, start| {
        let catalog = session.catalog(serial)?;
        let pos = permit.position();
        let before = session.vacant(serial, start, pos, catalog.clone())?;
        permit.require_source(&before)?;
        directory::check_keys(before.target_data().0, permit.name())?;
        journal(SaveStep::Before(&before))?;
        journal(SaveStep::Intent)?;
        let pointer = session.working_guard(serial, pos, &before)?;
        session.id += 1;
        let request = save_request(session.id, &pointer.folder, pos, permit.name())?;
        session.send(FILE, &request)?;
        session.await_created(&pointer, before.target_data().0)?;
        let after = session.created(serial, now_us()?, pos, catalog)?;
        journal(SaveStep::After(&after))?;
        permit.verify(&before, &after)
    })
}
