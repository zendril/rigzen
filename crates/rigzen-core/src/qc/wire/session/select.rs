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
    fn target_capture(&self) -> Result<Qc> {
        let (listing, repo) = self.target_data()?;
        self.capture()?.with_target(listing, repo)
    }
}

impl<T: Transport> Session<'_, T> {
    fn await_position(&mut self, before: &LiveSnapshot, requested: u32) -> Result<()> {
        let until = Instant::now() + Duration::from_secs(4);
        loop {
            // Read only. A stale source may still be visible briefly. Never
            // follow the device to a third position or send another update.
            let (p, scene, dirty) = self.selection()?;
            ensure!(
                p.folder == before.folder,
                "setlist changed during QC selection"
            );
            if p.index == Some(requested) {
                return Ok(());
            }
            ensure!(
                p.index == Some(before.position) && scene as usize == before.active_scene && !dirty,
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
        session.id += 1;
        let request = Select {
            action: UPDATE,
            id: session.id,
            folder: before.folder.clone(),
            position: index,
            factory: false,
        };
        session.send(POSITION, &request.encode_to_vec())?;
        session.await_position(&before, index)?;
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
