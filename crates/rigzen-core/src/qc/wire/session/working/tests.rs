//! Synthetic device. The emulated QC interprets the sparse port update
//! independently, without decoding it using the implementation under test.
use super::*;
use crate::{
    digest, firmware,
    qc::{
        self,
        preset::{Block, ParamValue, Preset, Split},
        source::repository::tests::example,
        wire::{Directory, WorkingPlan, vacant::Observation},
    },
    source::{Installer, Source},
};
use serde_json::json;
use std::collections::VecDeque;

fn bytes(tag: u8, data: &[u8]) -> Vec<u8> {
    let mut v = vec![tag];
    prost::encoding::encode_varint(data.len() as u64, &mut v);
    v.extend(data);
    v
}
fn listing() -> Vec<u8> {
    let mut d = bytes(10, b"local");
    d.extend(bytes(58, b"\x0a\x03old\x1a\x05Prior"));
    for _ in 1..256 {
        d.extend([58, 0])
    }
    d
}

fn device() -> String {
    digest(br#"["qc-device-v1","serial"]"#)
}

fn capture(t: u64) -> Result<Qc> {
    let dir = listing();
    let (listing, binding) = Directory::read_listing(&dir, 0, "Prior", device(), t)?;
    let grid = qc::source::tests::install_grid("Prior");
    let mut qc = qc::parse_binary(&grid)?;
    qc.firmware = Some(firmware::COROS.into());
    qc.active_scene = Some('A');
    let meta = serde_json::to_vec(&json!({"source":"live_working_grid","qc":qc,
        "session":{"device":"Quad Cortex","firmware":firmware::COROS,"position":0,"active_scene":0,
        "dirty":false,"directory":listing,"binding":binding}}))?;
    Qc::decode(digest(&meta), &meta, &grid)?.with_target(&dir, &example("abc", false))
}

fn buffer(phase: u8) -> Result<Preset> {
    let mut p = Preset::decode(qc::source::tests::neutral_grid()?.as_slice())?;
    p.name.clear();
    for i in [0, 2] {
        p.chains[i].split_control_points = vec![Split { split: -1, mix: -1 }];
    }
    if phase >= 1 {
        p.chains[0].in_portid = 1;
        p.chains[0].out_portid = 19;
    }
    if phase >= 2 {
        let original = Preset::decode(qc::source::tests::install_grid("Example").as_slice())?;
        let mut amp = Block::decode(original.chains[0].models[0].encode_to_vec().as_slice())?;
        for v in &mut amp.params {
            v.expression = Some(0);
            v.scene_mode = false;
            v.param_values = vec![ParamValue::from_float(0.0); 8];
        }
        p.chains[0].models[0] = amp;
        p.bypass[0].columns[0].scene_mode = Some(false);
    }
    if phase >= 3 {
        p.scene_labels[0] = "First".into();
    }
    Ok(p)
}

fn sample(time: u64, phase: u8) -> Result<VacantGrid> {
    observation(time, phase != 0, buffer(phase)?, 0)
}
fn observation(time: u64, dirty: bool, p: Preset, scene: u8) -> Result<VacantGrid> {
    VacantGrid::new(
        Observation {
            device: device(),
            observed_us: time,
            position: 7,
            active_scene: scene,
            dirty,
        },
        p.encode_to_vec(),
        listing(),
        example("abc", false),
    )
}
fn plan_with(mut p: Preset) -> Result<WorkingPlan> {
    p.name = "Example".into();
    let source = Source::draft(Some(&p.encode_to_vec()), None, None, None, None)?;
    Installer::source(&source, &Default::default(), None)?
        .qc_plan(capture(1)?, capture(2)?, 7, None)?
        .working(sample(3, 0)?)
}
fn plan() -> Result<WorkingPlan> {
    plan_with(buffer(3)?)
}
fn next(plan: WorkingPlan, phase: u8) -> Result<WorkingPlan> {
    let record = plan.record()?;
    plan.replay(&record, |n| {
        sample(4 + u64::from(phase) * 2 + n as u64, phase + n as u8)
    })
}

#[test]
fn ordered_working_evidence_cannot_skip_a_phase_or_authorize_a_save() -> Result<()> {
    assert!(plan()?.authorize("stale").is_err());
    let first = plan()?;
    assert_eq!(first.review()["phase"], "routing");
    let record = first.record()?;
    assert!(
        first
            .replay(&record, |n| sample(4 + n as u64, n as u8 * 2))
            .is_err()
    );
    let second = next(plan()?, 0)?;
    assert_eq!(second.review()["phase"], "models");
    assert!(second.replay(&record, |_| unreachable!()).is_err());
    let third = next(next(plan()?, 0)?, 1)?;
    assert_eq!(third.review()["phase"], "settings");
    assert_eq!(third.review()["request_count"], 1);
    let result = next(third, 2)?;
    assert_eq!(result.review()["phase"], "inspect");
    let id = result.review()["build_id"].as_str().unwrap().to_string();
    assert!(result.authorize(&id).is_err());
    Ok(())
}

#[test]
fn scene_values_need_explicit_selection_then_return_to_a_and_midi_stays_pending() -> Result<()> {
    fn prepared() -> Result<WorkingPlan> {
        let mut goal = buffer(2)?;
        let bright = &mut goal.chains[0].models[0].params[1];
        bright.scene_mode = true;
        bright.param_values[2] = ParamValue::from_float(1.);
        goal.midi_messages[0] = qc::preset::MidiMessage {
            kind: 3,
            channel: 1,
            param1: u32::MAX,
            param2: u32::MAX,
            param3: 0,
        };
        next(next(plan_with(goal)?, 0)?, 1)
    }
    let advance = |wrong: bool| -> Result<WorkingPlan> {
        let phase = prepared()?;
        let record = phase.record()?;
        assert_eq!(phase.review()["request_count"], 10);
        let scenes = [0, 0, 1, 2, 2, 3, 4, 5, 6, 7, 0];
        phase.replay(&record, |i| {
            let mut p = buffer(2)?;
            let v = &mut p.chains[0].models[0].params[1];
            v.scene_mode = i > 0;
            if i >= 4 {
                v.param_values[2] = ParamValue::from_float(1.)
            }
            let active = if wrong && i == 3 { 1 } else { scenes[i] };
            observation(8 + i as u64, true, p, active)
        })
    };
    assert!(advance(true).is_err());
    let verified = advance(false)?;
    let review = verified.review();
    assert_eq!(review["phase"], "inspect");
    assert_eq!(review["active_scene"], "A");
    assert_eq!(review["includes_midi_writes"], false);
    assert_eq!(review["midi_matches"], false);
    assert_eq!(review["planned_midi"]["on_load"]["0"]["param3"], 0);
    Ok(())
}

#[test]
fn defaults_protected_fields_assignments_and_collateral_drift_cannot_be_assumed() -> Result<()> {
    for fault in 0..5 {
        let mut p = buffer(2)?;
        match fault {
            0 => p.chains[0].models[0].hash = 1183,
            1 => {
                p.chains[0].models[0]
                    .params
                    .last_mut()
                    .unwrap()
                    .param_values = vec![ParamValue::from_float(0.25); 8]
            }
            2 => p.bypass[0].columns[0].scene_mode = Some(true),
            3 => p.scene_colors[4] += 1,
            _ => {
                p.tempo_program_data[0].params[2].param_values =
                    vec![ParamValue::from_float(0.5); 8]
            }
        }
        let phase = next(plan()?, 0)?;
        let record = phase.record()?;
        let mut changed = Some(observation(7, true, p, 0)?);
        assert!(
            phase
                .replay(&record, |n| if n == 0 {
                    sample(6, 1)
                } else {
                    Ok(changed.take().unwrap())
                })
                .is_err()
        );
    }
    let mut p = buffer(3)?;
    p.tempo_program_data[0].params[7].param_values = vec![ParamValue::from_float(0.5); 8];
    assert!(plan_with(p).is_err());
    Ok(())
}
#[derive(Default, Clone, Copy, PartialEq, Debug)]
enum Fault {
    #[default]
    None,
    Before,
    Backup,
    Intent,
    ChangedDuringBackup,
    UnknownDelivery,
    WrongPointer,
    Collateral,
    ReadbackLog,
}

#[derive(Default)]
struct Device {
    input: VecDeque<[u8; 129]>,
    fault: Fault,
    writes: usize,
    observations: usize,
}
impl Device {
    fn reply(&mut self, command: u16, mut data: Vec<u8>) {
        data.extend(command.to_le_bytes());
        data.extend([0; 6]);
        let last = (data.len() - 1) / 126;
        for (i, part) in data.chunks(126).enumerate() {
            let mut packet = [0; 129];
            packet[0] = 1;
            packet[1] = part.len() as u8;
            packet[2] = if i == 0 { 64 } else { 0 } | if i == last { 128 } else { 0 };
            packet[3..3 + part.len()].copy_from_slice(part);
            self.input.push_back(packet)
        }
    }
}

impl Transport for Device {
    fn receive(&mut self, _: Duration) -> Result<Option<[u8; 129]>> {
        Ok(self.input.pop_front())
    }
    fn send(&mut self, report: &[u8; 129]) -> Result<()> {
        let end = 3 + usize::from(report[1]) - 8;
        let cmd = u16::from_le_bytes([report[end], report[end + 1]]);
        let raw = &report[3..end];
        if matches!(cmd, KEEP_ALIVE | CONNECTION) {
            return Ok(());
        }
        let head = Request::decode(raw)?;
        let mut reply = Request {
            action: UPDATE,
            id: head.id,
        }
        .encode_to_vec();
        let written = self.writes != 0;
        match cmd {
            VERSION if head.action == READ => {
                reply.extend(bytes(34, b"4.1.0"));
                reply.extend(bytes(74, b"serial"));
                reply.extend([96, 0]);
            }
            VERSION => reply.extend([112, 1]),
            MODEL_REPO => reply.extend(bytes(26, &example("abc", false))),
            crate::qc::wire::GRID => {
                self.writes += 1;
                assert_eq!(self.writes, 1);
                assert_eq!(head.action, UPDATE);
                assert_eq!(&raw[reply.len()..], &[26, 8, 90, 6, 8, 1, 16, 19, 112, 0]);
                if self.fault == Fault::UnknownDelivery {
                    anyhow::bail!("delivery unknown")
                }
                return Ok(());
            }
            _ => {
                assert_eq!(head.action, READ, "unexpected command {cmd}");
                match cmd {
                    POSITION => {
                        reply.extend(bytes(26, b"local"));
                        reply.extend([
                            32,
                            if written && self.fault == Fault::WrongPointer {
                                1
                            } else {
                                7
                            },
                        ]);
                    }
                    SCENE => reply.extend([24, 0]),
                    DIRTY => reply.extend([24, u8::from(written)]),
                    FILE => {
                        reply.extend([24, 0]);
                        reply.extend(bytes(34, &listing()));
                    }
                    PRESET => {
                        self.observations += 1;
                        let mut data = buffer(u8::from(written))?;
                        if self.fault == Fault::Before
                            || (self.fault == Fault::ChangedDuringBackup && self.observations >= 3)
                            || (self.fault == Fault::Collateral && written)
                        {
                            data.scene_colors[4] += 2;
                        }
                        reply.extend(bytes(26, &data.encode_to_vec()));
                    }
                    _ => panic!("forbidden command {cmd}"),
                }
            }
        }
        self.reply(cmd, reply);
        Ok(())
    }
}

#[test]
fn single_volatile_update_only_after_backup_and_recheck_never_retry_or_rollback() -> Result<()> {
    use Fault::*;
    for fault in [
        None,
        Before,
        Backup,
        Intent,
        ChangedDuringBackup,
        UnknownDelivery,
        WrongPointer,
        Collateral,
        ReadbackLog,
    ] {
        let plan = plan()?;
        let id = plan.review()["build_id"].as_str().unwrap().to_string();
        let mut d = Device {
            fault,
            ..Default::default()
        };
        let mut events = vec![];
        let result = build_working(&mut d, plan.authorize(&id)?, |step| {
            let event = match step {
                WorkingStep::Before(_) => Backup,
                WorkingStep::Intent(1) => Intent,
                WorkingStep::Readback(1, _) => ReadbackLog,
                _ => panic!("unexpected journal step"),
            };
            events.push(event);
            ensure!(event != fault, "journal failure");
            Ok(())
        });
        assert_eq!(result.is_ok(), fault == None, "{fault:?} {result:?}");
        let sent = !matches!(fault, Before | Backup | Intent | ChangedDuringBackup);
        assert_eq!(d.writes, usize::from(sent), "{fault:?}");
        if sent {
            assert!(events.starts_with(&[Backup, Intent]));
        }
        if matches!(fault, None | Collateral | ReadbackLog) {
            assert_eq!(events, [Backup, Intent, ReadbackLog]);
        }
    }
    Ok(())
}
