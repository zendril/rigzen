//! A single QC Scene request, with no preset, MIDI table or parameter writes.
use super::*;
use crate::{capture::ScenePermit, qc::sweep::scene_index};

pub(crate) fn check_scene_midi(raw: &[u8]) -> Result<()> {
    let mut counts = [0usize; 3];
    for field in crate::qc::edit::fields(raw, 0..raw.len())? {
        if let Some(i) = [16, 17, 33].iter().position(|&t| field.tag == t) {
            ensure!(
                field.wire == prost::encoding::WireType::LengthDelimited
                    && crate::qc::source::midi_record(&raw[field.body])?.is_empty(),
                "a mapped scene requires empty QC MIDI tables"
            );
            counts[i] += 1;
        }
    }
    ensure!(
        counts == [12, 10, 120],
        "unexpected QC MIDI table lengths {counts:?}"
    );
    Ok(())
}

/// The same outputs must remain isolated through the H90 preflight and final read.
pub struct SceneOutputs {
    initial: crate::qc::sweep::Outputs,
    isolation: crate::qc::sweep::Isolation,
}

impl SceneOutputs {
    pub(super) fn new(
        initial: crate::qc::sweep::Outputs,
        isolation: crate::qc::sweep::Isolation,
    ) -> Result<Self> {
        initial.guard(isolation)?;
        Ok(Self { initial, isolation })
    }

    fn check(&self, current: crate::qc::sweep::Outputs) -> Result<()> {
        current.guard(self.isolation)?;
        ensure!(
            self.initial == current,
            "QC outputs changed during paired selection"
        );
        Ok(())
    }

    pub fn observe(&self, transport: &mut impl Transport) -> Result<LiveSnapshot> {
        connected(transport, |session, serial, start| {
            // ModelRepo enables the state stream on each newly opened handle.
            // Pin the selection across both output reads and the full sample.
            session.catalog(serial)?;
            let pointer = session.selection()?;
            ensure!(!pointer.2, "unexpected QC edits during paired selection");
            self.check(session.outputs()?)?;
            let readback = session.observe(serial, start)?;
            self.check(session.outputs()?)?;
            session.confirm_selection(&pointer)?;
            ensure!(
                pointer.0.folder == readback.folder
                    && pointer.0.index == Some(readback.position)
                    && pointer.1 as usize == readback.active_scene
                    && !readback.dirty,
                "QC selection changed during paired verification"
            );
            Ok(readback)
        })
    }
}

pub fn select_mapped_scene(
    transport: &mut impl Transport,
    permit: ScenePermit<'_, '_>,
    mut record: impl FnMut(bool, &LiveSnapshot) -> Result<()>,
) -> Result<SceneOutputs> {
    let plan = permit.0;
    connected(transport, |session, serial, start| {
        let before = session.snapshot(serial, start)?;
        let original = before.capture()?;
        plan.check_qc(None, &original, false)?;
        let outputs = session.outputs()?;
        outputs.guard(plan.isolation())?;
        record(false, &before)?;
        session.revalidate(serial, &before)?;
        ensure!(session.outputs()? == outputs, "QC output status changed");
        let target = scene_index(plan.target())?;
        if before.active_scene != target as usize {
            session.id += 1;
            let payload = sweep::scene_request(session.id, target);
            session.send(SCENE, &payload)?;
            let until = Instant::now() + Duration::from_secs(3);
            loop {
                std::thread::sleep(Duration::from_millis(45));
                let (p, scene, dirty) = session.selection()?;
                ensure!(
                    p.folder == before.folder && p.index == Some(before.position) && !dirty,
                    "unexpected QC change during scene selection"
                );
                if scene == target {
                    break;
                }
                ensure!(
                    scene as usize == before.active_scene && Instant::now() < until,
                    "QC scene transition uncertain. Do not retry"
                );
            }
        }
        let after = session.observe(serial, now_us()?)?;
        record(true, &after)?;
        plan.check_qc(Some(&original), &after.capture()?, true)?;
        ensure!(
            session.outputs()? == outputs,
            "QC output status changed during scene selection"
        );
        permit.confirm_qc()?;
        SceneOutputs::new(outputs, plan.isolation())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::qc::sweep::{Isolation, Outputs, Port};

    #[test]
    fn paired_guard_refuses_output_drift_even_if_still_isolated() -> Result<()> {
        let initial = Outputs {
            xlr_linked: Some(true),
            trs_linked: Some(true),
            headphones_plugged: Some(false),
            ports: [1, 2, 4, 5, 6, 7, 8, 9]
                .into_iter()
                .map(|id| Port {
                    id: Some(id),
                    muted: Some(true),
                    plugged: Some(false),
                })
                .collect(),
        };
        let guard = SceneOutputs {
            initial: initial.clone(),
            isolation: Isolation {
                xlr_disconnected: false,
                headphones_off: true,
                h90_slot: None,
            },
        };
        guard.check(initial.clone())?;
        let mut changed = initial;
        changed.headphones_plugged = Some(true);
        changed.guard(guard.isolation)?;
        assert!(guard.check(changed.clone()).is_err());
        changed.ports[1].muted = Some(false);
        assert!(guard.check(changed).is_err());
        Ok(())
    }
}
