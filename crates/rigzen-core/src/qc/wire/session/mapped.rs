//! A single QC Scene request, with no preset, MIDI table or parameter writes.
use super::*;
use crate::{capture::ScenePermit, qc::sweep::scene_index};
#[cfg(test)]
mod wire_tests;

pub(crate) fn check_scene_midi(raw: &[u8]) -> Result<()> {
    scene_midi(raw, None).map(|_| ())
}

/// Accept a silent control or exactly one bank-free PC in the V2 table.
/// Retain the observed index. Do not infer a physical switch from it.
pub(crate) fn native_scene_pc(raw: &[u8], title: &str, program: u8) -> Result<Option<usize>> {
    ensure!(
        crate::qc::decode_binary(raw)?.name == title,
        "unexpected QC grid name"
    );
    ensure!(program < 99, "expected PC 0 through 98 for an H90 scene");
    scene_midi(raw, Some(program))
}

fn scene_midi(raw: &[u8], expected: Option<u8>) -> Result<Option<usize>> {
    let mut counts = [0usize; 3];
    let mut found = None;
    for field in crate::qc::edit::fields(raw, 0..raw.len())? {
        if let Some(i) = [16, 17, 33].iter().position(|&t| field.tag == t) {
            ensure!(
                field.wire == prost::encoding::WireType::LengthDelimited,
                "unexpected MIDI encoding"
            );
            let bytes = crate::qc::source::midi_record(&raw[field.body])?;
            if !bytes.is_empty() {
                let program = expected.context("a mapped scene requires empty QC MIDI tables")?;
                let m = crate::qc::preset::MidiMessage::decode(bytes.as_slice())?;
                ensure!(
                    i == 2
                        && found.is_none()
                        && m.kind == 3
                        && m.channel == 1
                        && m.param1 == u32::MAX
                        && m.param2 == u32::MAX
                        && m.param3 == u32::from(program),
                    "native trial requires empty tables or one matching bank-free channel 1 footswitch PC"
                );
                found = Some(counts[i]);
            }
            counts[i] += 1;
        }
    }
    ensure!(
        counts == [12, 10, 120],
        "unexpected QC MIDI table lengths {counts:?}"
    );
    Ok(found)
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
    record: impl FnMut(bool, &LiveSnapshot) -> Result<()>,
) -> Result<SceneOutputs> {
    ensure!(
        permit.0.probe().is_none(),
        "use the monitored native scene trial"
    );
    select_scene(transport, permit, || Ok(()), record)
}

impl ScenePermit<'_, '_> {
    /// The host selector cannot consume this permit. Start the input window
    /// after revalidation and immediately before the request or switch prompt.
    pub fn observe_native_scene(
        self,
        transport: &mut impl Transport,
        input: &str,
        arm: impl FnOnce(bool) -> Result<()>,
        record: impl FnMut(bool, &LiveSnapshot) -> Result<()>,
    ) -> Result<SceneOutputs> {
        self.0
            .probe()
            .context("expected a native scene observation")?
            .check_input(input)?;
        let physical = self.0.physical_switch();
        select_scene(transport, self, || arm(physical), record)
    }
}

fn select_scene(
    transport: &mut impl Transport,
    permit: ScenePermit<'_, '_>,
    arm: impl FnOnce() -> Result<()>,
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
        arm()?;
        if plan.physical_switch() {
            // The host sends no scene or PC request for a footswitch observation.
            let until = Instant::now() + Duration::from_secs(12);
            loop {
                std::thread::sleep(Duration::from_millis(100));
                let (p, scene, dirty) = session.selection()?;
                ensure!(
                    p.folder == before.folder && p.index == Some(before.position) && !dirty,
                    "unexpected QC change"
                );
                ensure!(
                    Instant::now() < until,
                    "physical scene switch timed out. Do not retry"
                );
                if scene == target {
                    break;
                }
                ensure!(
                    scene as usize == before.active_scene,
                    "expected one physical scene change"
                );
            }
        } else if before.active_scene != target as usize {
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
    fn native_filter_allows_only_one_matching_bank_free_v2_entry() -> Result<()> {
        use prost::Message;
        let mut preset = crate::qc::decode_binary(&crate::qc::source::tests::neutral_grid()?)?;
        let pc = crate::qc::preset::MidiMessage {
            kind: 3,
            channel: 1,
            param1: u32::MAX,
            param2: u32::MAX,
            param3: 0,
        };
        preset.midi_messages_general_v2[12] = pc;
        let raw = preset.encode_to_vec();
        let fields = crate::qc::edit::fields(&raw, 0..raw.len())?;
        let body = &crate::qc::edit::messages(&fields, 33)?[12];
        // The decoder accepts a zero PC spelled out explicitly. Reject a
        // repeated scalar or an unrecognized field even if the PC agrees.
        for (extra, ok) in [([40, 0], true), ([16, 1], false), ([48, 1], false)] {
            let mut altered = raw.clone();
            assert_eq!(altered[body.start - 1] as usize, body.len());
            altered[body.start - 1] += 2;
            altered.splice(body.end..body.end, extra);
            assert_eq!(native_scene_pc(&altered, "Neutral", 0).is_ok(), ok);
        }
        assert_eq!(
            native_scene_pc(&preset.encode_to_vec(), "Neutral", 0)?,
            Some(12)
        );
        assert!(check_scene_midi(&preset.encode_to_vec()).is_err());
        assert!(native_scene_pc(&preset.encode_to_vec(), "Neutral", 1).is_err());
        preset.midi_messages_general_v2[12].param2 = 0;
        assert!(native_scene_pc(&preset.encode_to_vec(), "Neutral", 0).is_err());
        preset.midi_messages_general_v2[12] = pc;
        preset.midi_messages_general[1] = pc;
        assert!(native_scene_pc(&preset.encode_to_vec(), "Neutral", 0).is_err());
        preset.midi_messages_general[1] = Default::default();
        preset.midi_messages[1] = pc;
        assert!(native_scene_pc(&preset.encode_to_vec(), "Neutral", 0).is_err());
        preset.midi_messages[1] = Default::default();
        preset.midi_messages_general_v2[12].channel = 2;
        assert!(native_scene_pc(&preset.encode_to_vec(), "Neutral", 0).is_err());
        preset.midi_messages_general_v2[12] = pc;
        preset.midi_messages_general_v2[99] = pc;
        assert!(native_scene_pc(&preset.encode_to_vec(), "Neutral", 0).is_err());
        preset.midi_messages_general_v2[99] = Default::default();
        preset.midi_messages_general_v2.pop();
        assert!(native_scene_pc(&preset.encode_to_vec(), "Neutral", 0).is_err());
        Ok(())
    }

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
