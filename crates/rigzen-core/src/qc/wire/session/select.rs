//! Guarded recall within the already selected local folder. A position
//! update has no preset bytes, labels, transport retries or save mode.
use super::*;
use crate::{capture::SelectionPermit, qc::wire::VacantGrid};

#[derive(Message)]
struct Select {
    #[prost(uint32, required, tag = "1")]
    action: u32,
    #[prost(uint64, required, tag = "2")]
    id: u64,
    #[prost(string, required, tag = "3")]
    folder: String,
    #[prost(uint32, required, tag = "4")]
    position: u32,
    #[prost(bool, required, tag = "5")]
    factory: bool,
}

pub enum SelectionStep<'a> {
    Before(&'a LiveSnapshot),
    Named(&'a LiveSnapshot),
    Vacant(&'a VacantGrid),
}

impl LiveSnapshot {
    pub(super) fn target_capture(&self) -> Result<Qc> {
        let (listing, repo) = self.target_data()?;
        self.capture()?.with_target(listing, repo)
    }
}

impl<T: Transport> Session<'_, T> {
    pub(super) fn change_position(
        &mut self,
        folder: &str,
        from: u32,
        active: usize,
        source_dirty: bool,
        requested: u32,
    ) -> Result<()> {
        self.id += 1;
        let request = Select {
            action: UPDATE,
            id: self.id,
            folder: folder.to_owned(),
            position: requested,
            factory: false,
        };
        self.send(POSITION, &request.encode_to_vec())?;
        let until = Instant::now() + Duration::from_secs(4);
        loop {
            // Read only. A stale source may still be visible briefly. Never
            // follow the device to a third position or send another update.
            let (p, scene, dirty) = self.selection()?;
            ensure!(p.folder == folder, "setlist changed during QC selection");
            if p.index == Some(requested) {
                return Ok(());
            }
            ensure!(
                p.index == Some(from) && scene as usize == active && dirty == source_dirty,
                "unexpected selection or unsaved changes after QC position request"
            );
            ensure!(
                Instant::now() < until,
                "QC remained on the source after position request"
            );
            std::thread::sleep(Duration::from_millis(60));
        }
    }
}

/// Back up a fresh target observation on the exclusive session before
/// rechecking all guards. Exactly one position update, followed by reads.
/// Retain the actual observations even when the buffer is unsuitable.
pub fn select_position<T: Transport>(
    transport: &mut T,
    permit: SelectionPermit,
    mut journal: impl FnMut(SelectionStep<'_>) -> Result<()>,
) -> Result<serde_json::Value> {
    connected(transport, |session, serial, start| {
        let before = session.snapshot(serial, start)?;
        let source = before.target_capture()?;
        permit.require_source(&source)?;
        let pos = permit.position();
        let index = u32::from(pos);
        if permit.vacant() {
            directory::vacant(&before.listing, pos)?;
        }
        // One catalog read per session. The after archive carries this
        // handshake's catalog together with new directory and grid reads.
        let catalog = before.target_data()?.1.to_vec();
        journal(SelectionStep::Before(&before))?;
        session.revalidate(serial, &before)?;
        session.change_position(
            &before.folder,
            before.position,
            before.active_scene,
            false,
            index,
        )?;
        if permit.vacant() {
            let after = session.vacant(serial, now_us()?, pos, catalog)?;
            journal(SelectionStep::Vacant(&after))?;
            permit.verify_vacant(&source, &after)
        } else {
            let mut after = session.observe(serial, now_us()?)?;
            after.model_repo = Some(catalog);
            journal(SelectionStep::Named(&after))?;
            permit.verify_named(&source, &after.target_capture()?)
        }
    })
}

pub enum VacantSelectionStep<'a> {
    Before(&'a VacantGrid),
    Intent,
    Named(&'a LiveSnapshot),
    Vacant(&'a VacantGrid),
}

/// Exactly one local switch away from a clean, empty, untitled position.
/// Recheck the working state after all pre-send journal writes have finished.
pub fn select_from_vacant<T: Transport>(
    transport: &mut T,
    permit: crate::capture::VacantSelectionPermit,
    mut journal: impl FnMut(VacantSelectionStep<'_>) -> Result<()>,
) -> Result<serde_json::Value> {
    connected(transport, |session, serial, start| {
        let catalog = session.catalog(serial)?;
        let before = session.vacant(serial, start, permit.from(), catalog.clone())?;
        permit.require_source(&before)?;
        journal(VacantSelectionStep::Before(&before))?;
        journal(VacantSelectionStep::Intent)?;
        let pointer = session.working_guard(serial, permit.from(), &before)?;
        session.change_position(
            &pointer.folder,
            permit.from().into(),
            0,
            false,
            permit.to().into(),
        )?;
        if permit.vacant() {
            let after = session.vacant(serial, now_us()?, permit.to(), catalog)?;
            journal(VacantSelectionStep::Vacant(&after))?;
            permit.verify_vacant(&before, &after)
        } else {
            let mut after = session.observe(serial, now_us()?)?;
            after.model_repo = Some(catalog);
            journal(VacantSelectionStep::Named(&after))?;
            permit.verify_named(&before, &after.target_capture()?)
        }
    })
}

pub enum DiscardStep<'a> {
    Before(&'a VacantGrid),
    Intent,
    After(&'a LiveSnapshot),
}

/// One explicitly authorized transition from an unsaved, unnamed trial
/// to a named local preset. A late failure must never lead to a retry.
pub fn discard_trial<T: Transport>(
    transport: &mut T,
    permit: crate::capture::DiscardPermit,
    mut journal: impl FnMut(DiscardStep<'_>) -> Result<()>,
) -> Result<serde_json::Value> {
    connected(transport, |session, serial, start| {
        let catalog = session.catalog(serial)?;
        let before = session.vacant(serial, start, permit.from(), catalog.clone())?;
        permit.require_trial(&before)?;
        journal(DiscardStep::Before(&before))?;
        let pointer = session.working_guard(serial, permit.from(), &before)?;
        journal(DiscardStep::Intent)?;
        session.change_position(
            &pointer.folder,
            permit.from().into(),
            (before.scene() as u8 - b'A') as usize,
            true,
            permit.to().into(),
        )?;
        let mut after = session.observe(serial, now_us()?)?;
        after.model_repo = Some(catalog);
        journal(DiscardStep::After(&after))?;
        permit.verify(&before, &after.target_capture()?)
    })
}

pub enum LeaveStep<'a> {
    Before(&'a super::super::CreatedGrid),
    After(&'a LiveSnapshot),
}

/// Switch from the clean CREATE result only. In this narrowly scoped
/// operation the directory can have the new name before the buffer does.
pub fn leave_created<T: Transport>(
    transport: &mut T,
    permit: &crate::qc::wire::LeavePermit<'_>,
    mut journal: impl FnMut(LeaveStep<'_>) -> Result<()>,
) -> Result<serde_json::Value> {
    connected(transport, |session, serial, start| {
        let catalog = session.catalog(serial)?;
        let before = session.created(serial, start, permit.from(), catalog.clone())?;
        permit.require_source(&before)?;
        journal(LeaveStep::Before(&before))?;
        let pointer = session.guard_buffer(
            serial,
            permit.from(),
            'A',
            false,
            before.target_data().0,
            |bytes| bytes == before.working_grid(),
        )?;
        session.change_position(
            &pointer.folder,
            permit.from().into(),
            0,
            false,
            permit.via().into(),
        )?;
        let mut after = session.observe(serial, now_us()?)?;
        after.model_repo = Some(catalog);
        journal(LeaveStep::After(&after))?;
        permit.verify(&before, &after.target_capture()?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn position_zero_and_local_folder_are_explicit() {
        for (position, encoded) in [(0, vec![0]), (17, vec![17]), (255, vec![255, 1])] {
            let update = Select {
                action: UPDATE,
                id: 1000,
                folder: "local".into(),
                position,
                factory: false,
            };
            let mut expected = b"\x08\x01\x10\xe8\x07\x1a\x05local\x20".to_vec();
            expected.extend(encoded);
            expected.extend([40, 0]);
            assert_eq!(update.encode_to_vec(), expected);
        }
    }
}
