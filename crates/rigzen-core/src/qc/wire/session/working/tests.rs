//! Synthetic device. The emulated QC interprets the sparse port update
//! independently, without decoding it using the implementation under test.
use super::*;
use crate::{
    digest, firmware,
    qc::{
        self,
        preset::{Block, ParamValue, Preset, Split},
        source::repository::tests::example_for,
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

fn prior() -> Result<Preset> {
    let mut p = buffer(3)?;
    p.name = "Prior".into();
    p.midi_messages[0] = pc(98);
    Ok(p)
}
fn capture(t: u64) -> Result<Qc> {
    make_capture(t, listing(), 0, "Prior", prior()?.encode_to_vec())
}
fn make_capture(t: u64, dir: Vec<u8>, position: u32, name: &str, grid: Vec<u8>) -> Result<Qc> {
    scene_capture(t, dir, position, name, grid, 'A', false)
}
fn scene_capture(
    t: u64,
    dir: Vec<u8>,
    position: u32,
    name: &str,
    grid: Vec<u8>,
    scene: char,
    dirty: bool,
) -> Result<Qc> {
    let (listing, binding) = Directory::read_listing(&dir, position, name, device(), t)?;
    let mut qc = qc::parse_binary(&grid)?;
    qc.firmware = Some(firmware::COROS.into());
    qc.active_scene = Some(scene);
    let meta = serde_json::to_vec(&json!({"source":"live_working_grid","qc":qc,
        "session":{"device":"Quad Cortex","firmware":firmware::COROS,"position":position,"active_scene":scene as u8 - b'A',
        "dirty":dirty,"directory":listing,"binding":binding}}))?;
    Qc::decode(digest(&meta), &meta, &grid)?.with_target(&dir, &working_catalog())
}

// Include the combined splitter in the same synthetic catalog for both
// preflight and independent working readbacks.
fn working_catalog() -> Vec<u8> {
    let bytes = qc::source::tests::install_grid("Example");
    let mut p = Preset::decode(bytes.as_slice()).unwrap();
    let mut splitter = Block::decode(p.chains[0].mixer[0].encode_to_vec().as_slice()).unwrap();
    splitter.hash = 10004;
    p.chains[2].combined_splitter = vec![splitter];
    p.chains[0].models[1] = tone::cabinet(false);
    p.bypass[0].columns[1].scene_mode = Some(false);
    example_for(&p.encode_to_vec(), "abc", false)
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
        working_catalog(),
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
fn placement_continuation_rechecks_every_insert_and_independent_buffer_and_never_reissues()
-> Result<()> {
    fn both() -> Result<Preset> {
        let mut grid = buffer(2)?;
        let clone = Block::decode(grid.chains[0].models[0].encode_to_vec().as_slice())?;
        grid.chains[0].models[2] = clone;
        grid.bypass[0].columns[2].scene_mode = Some(false);
        Ok(grid)
    }
    let models = || next(plan_with(both()?)?, 0);
    let original = models()?;
    let record = original.record()?;
    assert_eq!(original.review()["request_count"], 2);
    let prefix = |n: usize| sample(6 + n as u64, 1 + n as u8);
    let continue_with = |n, check| models()?.continue_placement(&record, n, prefix, check);
    assert!(continue_with(0, sample(8, 2)?).is_err());
    assert!(continue_with(2, sample(8, 2)?).is_err());
    assert!(continue_with(1, sample(7, 2)?).is_err());
    assert!(continue_with(1, sample(8, 1)?).is_err());
    assert!(continue_with(1, observation(8, true, both()?, 0)?).is_err());
    assert!(continue_with(1, observation(8, true, buffer(2)?, 1)?).is_err());
    assert!(
        models()?
            .continue_placement(&record, 1, |n| sample(6 + n as u64, 1), sample(8, 2)?)
            .is_err()
    );
    assert!(
        models()?
            .continue_placement(b"{}", 1, prefix, sample(8, 2)?)
            .is_err()
    );
    let next = continue_with(1, sample(8, 2)?)?;
    assert_ne!(next.review()["build_id"], original.review()["build_id"]);
    assert_eq!(
        next.review()["placement_continuation"]["verified_insertions"],
        1
    );
    assert_eq!(
        next.review()["changes"],
        json!([original.review()["changes"][1]])
    );
    let remaining = next.record()?;
    let ident = next.review()["build_id"].as_str().unwrap();
    let last = |n| {
        if n == 0 {
            sample(9, 2)
        } else {
            observation(10, true, both()?, 0)
        }
    };
    let result = continue_with(1, sample(8, 2)?)?.inspect_models(
        ident,
        &remaining,
        last,
        observation(11, true, both()?, 0)?,
    )?;
    assert_eq!(result.report["insertion_readbacks"], 2);
    assert_eq!(result.report["prior_insertion_readbacks"], 1);
    assert_eq!(result.report["final_phase_insertion_readbacks"], 1);
    assert_eq!(result.report["models"].as_object().unwrap().len(), 2);
    let mut forged: serde_json::Value = serde_json::from_slice(&remaining)?;
    forged["placement_continuation"]["verified_insertions"] = json!(2);
    assert!(
        continue_with(1, sample(8, 2)?)?
            .inspect_models(
                ident,
                &serde_json::to_vec_pretty(&forged)?,
                last,
                observation(11, true, both()?, 0)?
            )
            .is_err()
    );
    let done = next.replay(&remaining, |n| {
        if n == 0 {
            sample(9, 2)
        } else {
            observation(10, true, both()?, 0)
        }
    })?;
    assert_eq!(done.review()["phase"], "inspect");
    Ok(())
}

#[test]
fn earlier_two_step_latch_journal_needs_exact_assignment_and_an_independent_match() -> Result<()> {
    fn assigned() -> Result<Preset> {
        let mut grid = buffer(2)?;
        grid.stomp_mode_assignments.push(qc::preset::Stomp {
            row: 0,
            column: 0,
            stomp_index: 2,
            kind: Some(0),
        });
        grid.stomp_is_momentary.insert(2, false);
        Ok(grid)
    }
    let settings = || next(next(plan_with(assigned()?)?, 0)?, 1);
    let phase = settings()?;
    assert_eq!(phase.review()["request_count"], 1);
    let mut old = phase.review().clone();
    old["changes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"operation":"setting","change":{"op":"momentary","index":2,"enabled":false}}));
    old["request_count"] = 2.into();
    old.as_object_mut().unwrap().remove("build_id");
    old["build_id"] = digest(&serde_json::to_vec(&old)?).into();
    let record = serde_json::to_vec_pretty(&old)?;
    let observed = |i: usize| {
        if i == 0 {
            sample(8, 2)
        } else {
            observation(9, true, assigned()?, 0)
        }
    };
    assert!(settings()?.replay(&record, observed).is_err());
    let verify =
        |bytes: &[u8], n, check| settings()?.verify_automatic_latch(bytes, n, observed, check);
    assert!(verify(&record, 2, observation(10, true, assigned()?, 0)?).is_err());
    assert!(verify(&record, 1, observation(9, true, assigned()?, 0)?).is_err());
    assert!(verify(&record, 1, sample(10, 2)?).is_err());
    assert!(verify(&phase.record()?, 1, observation(10, true, assigned()?, 0)?).is_err());
    let accepted = verify(&record, 1, observation(10, true, assigned()?, 0)?)?;
    assert_eq!(accepted.review()["phase"], "inspect");
    assert_eq!(accepted.review()["request_count"], 0);
    Ok(())
}

#[test]
fn scene_bypass_interruption_needs_the_exact_final_change_and_an_unattempted_suffix() -> Result<()>
{
    let grid = |step: usize| -> Result<Preset> {
        let mut p = buffer(step.min(2) as u8)?;
        if step >= 2 {
            let pedal = &mut p.chains[0].models[0];
            pedal.hash = 46;
            pedal.params.truncate(5);
            let bypass = &mut p.bypass[0].columns[0];
            bypass.scene_mode = Some(step >= 3);
            bypass.scenes[0].bypass = step >= 4;
            bypass.scenes[1].bypass = step >= 5;
        }
        Ok(p)
    };
    let mut target = grid(5)?;
    target.name = "Switch".into();
    let source = Source::draft(Some(&target.encode_to_vec()), None, None, None, None)?;
    let catalog =
        qc::source::repository::tests::example_for(&target.encode_to_vec(), "synthetic", false);
    let capture = |t| -> Result<_> {
        let dir = listing();
        let (entries, binding) = Directory::read_listing(&dir, 0, "Prior", device(), t)?;
        let data = prior()?.encode_to_vec();
        let mut q = qc::parse_binary(&data)?;
        q.firmware = Some(firmware::COROS.into());
        q.active_scene = Some('A');
        let meta = serde_json::to_vec(&json!({"source":"live_working_grid","qc":q,
            "session":{"device":"Quad Cortex","firmware":firmware::COROS,"position":0,
            "active_scene":0,"dirty":false,"directory":entries,"binding":binding}}))?;
        Qc::decode(digest(&meta), &meta, &data)?.with_target(&dir, &catalog)
    };
    let at = |observed_us: u64, n: usize, active_scene: u8| -> Result<_> {
        VacantGrid::new(
            Observation {
                device: device(),
                observed_us,
                position: 7,
                active_scene,
                dirty: n > 0,
            },
            grid(n)?.encode_to_vec(),
            listing(),
            catalog.clone(),
        )
    };
    let plan = || -> Result<_> {
        let start = Installer::source(&source, &Default::default(), None)?.qc_plan(
            capture(1)?,
            capture(2)?,
            7,
            None,
        )?;
        assert_eq!(
            start.report()["can_stage"],
            true,
            "{}",
            start.report()["preflight"]
        );
        let mut p = start.working(at(3, 0, 0)?)?;
        for i in 0..2 {
            let record = p.record()?;
            p = p.replay(&record, |n| at((4 + 2 * i + n) as u64, i + n, 0))?;
        }
        Ok(p)
    };
    let read = |n| at(8 + n as u64, 2 + n, 0);
    let phase = plan()?;
    let record = phase.record()?;
    let id = phase.review()["build_id"].as_str().unwrap().to_owned();
    let changes = phase.review()["changes"].as_array().unwrap();
    assert_eq!(changes[0]["change"]["op"], "assign_bypass");
    assert_eq!(changes[1]["change"]["op"], "bypass");
    let suffix = json!(&changes[2..]);
    for (count, applied, recheck, scene) in [
        (1, 3, 3, 0),
        (2, 3, 3, 0),
        (2, 5, 5, 0),
        (2, 4, 3, 0),
        (2, 4, 4, 1),
        (3, 4, 4, 0),
    ] {
        assert!(
            plan()?
                .continue_bypass(
                    &record,
                    count,
                    read,
                    at(10, applied, scene)?,
                    at(11, recheck, 0)?
                )
                .is_err()
        );
    }
    assert!(
        plan()?
            .continue_bypass(&record, 2, read, at(10, 4, 0)?, at(10, 4, 0)?)
            .is_err()
    );
    let resumed = phase.continue_bypass(&record, 2, read, at(10, 4, 0)?, at(11, 4, 0)?)?;
    assert_eq!(resumed.review()["changes"], suffix);
    assert_ne!(resumed.review()["build_id"], id);
    let scenes = [0, 1, 1, 2, 3, 4, 5, 6, 7, 0];
    let record = resumed.record()?;
    let done = resumed.replay(&record, |n| {
        at(12 + n as u64, if n < 2 { 4 } else { 5 }, scenes[n])
    })?;
    assert_eq!(done.review()["phase"], "inspect");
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
fn pc(value: u32) -> qc::preset::MidiMessage {
    qc::preset::MidiMessage {
        kind: 3,
        channel: 6,
        param1: u32::MAX,
        param2: u32::MAX,
        param3: value,
    }
}

fn paired_plan(slot: u8, index: usize, verified: bool) -> Result<crate::source::QcPlan> {
    paired_plan_via(slot, index, verified, 98)
}

fn via_capture(t: u64, value: u32) -> Result<Qc> {
    let mut grid = prior()?;
    grid.midi_messages[0] = pc(value);
    make_capture(t, listing(), 0, "Prior", grid.encode_to_vec())
}

fn paired_plan_via(
    slot: u8,
    index: usize,
    verified: bool,
    value: u32,
) -> Result<crate::source::QcPlan> {
    use crate::{
        h90,
        source::{InstalledPrograms, Load},
    };
    let mut desired = buffer(3)?;
    desired.name = "Stage".into();
    desired.midi_messages[index] = pc(u32::from(slot - 1));
    let raw = h90::source::tests::program(false, None);
    let source = Source::draft(
        Some(&desired.encode_to_vec()),
        Some(&raw),
        None,
        Some(Load {
            channel: 6,
            first_pc: 0,
            slot,
        }),
        None,
    )?;
    let installer = Installer::source(&source, &Default::default(), None)?;
    let (saved, on_load) = h90::install::load_evidence(slot, &raw)?;
    let role = verified.then_some(InstalledPrograms {
        saved: &saved,
        on_load: &on_load,
        manual: None,
    });
    installer.qc_plan_with_programs(
        via_capture(1, value)?,
        via_capture(2, value)?,
        7,
        None,
        role,
    )
}

#[test]
fn qc_only_readiness_matches_a_verified_finish_without_a_pedal_or_detour() -> Result<()> {
    let source =
        |preset: &Preset| Source::draft(Some(&preset.encode_to_vec()), None, None, None, None);
    let mut preset = buffer(3)?;
    preset.name = "Example".into();
    let check = |p: &Preset| -> Result<_> {
        let src = source(p)?;
        let review =
            Installer::source(&src, &Default::default(), None)?.readiness(None, None, None)?;
        Ok((review, src.session(false)?.capabilities(true)?))
    };
    let (ready, view) = check(&preset)?;
    assert_eq!(ready["summary"]["qc_install_blocked"], 0);
    assert_eq!(
        ready["presets"]["preset"]["qc_only"]["round_trip_via"],
        false
    );
    assert_eq!(view["qc"]["install_workflow"], "qc_only");
    assert_eq!(view["qc"]["install_blockers"], json!([]));
    assert_eq!(
        view["qc"]["paired_install_blockers"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let complete = || next(next(next(plan()?, 0)?, 1)?, 2);
    assert!(complete()?.save(Some(0)).is_err());
    assert!(complete()?.on_load(1).is_err());
    let save = complete()?.save(None)?;
    assert!(save.review()["on_load"].is_null());
    assert_eq!(save.review()["selection_count"], 0);
    assert_eq!(save.review()["reads_h90"], false);
    preset.midi_messages[0] = pc(0);
    let (blocked, view) = check(&preset)?;
    assert_eq!(blocked["summary"]["qc_install_blocked"], 1);
    assert_eq!(view["qc"]["install_workflow"], "unresolved_midi");
    assert_eq!(
        view["qc"]["install_blockers"],
        json!(["qc_install_needs_declared_h90_load_role"])
    );
    preset.midi_messages[0] = Default::default();
    preset.midi_messages_general_v2[0] = pc(0);
    assert_eq!(check(&preset)?.0["summary"]["qc_install_blocked"], 1);
    Ok(())
}

#[test]
fn readiness_checks_real_starting_fields_and_rejects_a_dirty_or_stale_blank() -> Result<()> {
    let mut target = buffer(3)?;
    target.name = "Goal".into();
    let run = |p: &Preset, t, dirty| -> Result<serde_json::Value> {
        let d = Source::draft(Some(&p.encode_to_vec()), None, None, None, None)?;
        let review = Installer::source(&d, &Default::default(), None)?.readiness(
            Some(&capture(2)?),
            None,
            Some(&observation(t, dirty, buffer(0)?, 0)?),
        )?;
        Ok(review["presets"]["preset"]["blank_comparison"].clone())
    };
    let good = run(&target, 3, false)?;
    assert_eq!(good["initial_phase_supported"], true);
    assert_eq!(good["request_counts"]["insertions"], 1);
    assert_eq!(good["inserted_defaults_checked"], false);
    assert!(run(&target, 2, false).is_err());
    assert!(run(&target, 3, true).is_err());
    target.volume = Some(0.75);
    let result = run(&target, 3, false)?;
    assert_eq!(result["initial_phase_supported"], false);
    assert_eq!(
        result["protected_differences"],
        serde_json::json!(["volume"])
    );
    Ok(())
}

#[test]
fn unsaved_trial_requires_the_exact_source_blank_and_midi_role() -> Result<()> {
    let selection = capture(1)?.plan_selection(capture(2)?, 7, None)?;
    let wrong = capture(1)?.plan_selection(capture(2)?, 8, None)?;
    let source = paired_plan(1, 0, true)?;
    let plan = source.trial_sequence(&selection, Some(1), false)?;
    assert_eq!(plan["placement"]["on_load"]["program_change"], 0);
    assert_eq!(plan["includes_save"], false);
    assert_eq!(plan["writes_h90"], false);
    assert_eq!(plan["max_preset_switches"], 1);
    assert!(source.trial_sequence(&wrong, Some(1), false).is_err());
    assert!(source.trial_sequence(&selection, Some(2), false).is_err());
    assert!(source.trial_sequence(&selection, None, false).is_err());
    assert!(source.trial_sequence(&selection, Some(1), true).is_err());
    assert!(
        paired_plan(1, 0, false)?
            .trial_sequence(&selection, None, false)
            .is_err()
    );
    let mut desired = buffer(3)?;
    desired.name = "Trial".into();
    let plain = Source::draft(Some(&desired.encode_to_vec()), None, None, None, None)?;
    let qc = Installer::source(&plain, &Default::default(), None)?.qc_plan(
        capture(1)?,
        capture(2)?,
        7,
        None,
    )?;
    let no_midi = qc.trial_sequence(&selection, None, false)?;
    assert_ne!(plan["trial_id"], no_midi["trial_id"]);
    assert_eq!(no_midi["reads_h90"], false);
    assert_eq!(no_midi["includes_midi_settings"], false);
    assert!(qc.trial_sequence(&selection, Some(1), false).is_err());
    assert!(qc.trial_sequence(&selection, None, true).is_err());
    Ok(())
}

#[test]
fn trial_rejects_a_false_receipt_repeat_reads_and_any_working_drift() -> Result<()> {
    let first = plan()?;
    let record = first.record()?;
    assert!(
        first
            .replay_completed(&record, b"{}", |i| sample(4 + i as u64, i as u8))
            .is_err()
    );
    let pending = next(next(plan()?, 0)?, 1)?;
    assert!(
        pending
            .check_trial(&sample(14, 3)?, &sample(15, 3)?)
            .is_err()
    );
    let ready = next(pending, 2)?;
    let report = ready.check_trial(&sample(14, 3)?, &sample(15, 3)?)?;
    assert_eq!(report["directory_records_unchanged"], 256);
    assert_eq!(report["on_load"], serde_json::Value::Null);
    assert!(ready.check_trial(&sample(14, 3)?, &sample(14, 3)?).is_err());
    assert!(ready.check_trial(&sample(9, 3)?, &sample(15, 3)?).is_err());
    assert!(ready.check_trial(&sample(14, 3)?, &sample(15, 2)?).is_err());
    assert!(
        ready
            .check_trial(&sample(14, 3)?, &observation(15, true, buffer(3)?, 2)?)
            .is_err()
    );
    let loaded = |t| {
        let mut p = buffer(3)?;
        p.midi_messages[0] = pc(0);
        observation(t, true, p, 0)
    };
    let open = for_role(1, 0, true)?;
    assert!(open.check_trial(&sample(14, 3)?, &sample(15, 3)?).is_err());
    let phase = open.on_load(1)?;
    let review = phase.record()?;
    let done = phase.replay(&review, |i| if i == 0 { sample(12, 3) } else { loaded(13) })?;
    assert_eq!(
        done.check_trial(&loaded(14)?, &loaded(15)?)?["on_load"]["program_change"],
        0
    );
    assert!(done.check_trial(&loaded(14)?, &sample(15, 3)?).is_err());
    Ok(())
}

#[test]
fn complete_installation_review_pins_both_switches_and_installed_program() -> Result<()> {
    let qc = paired_plan(1, 0, true)?;
    let select = capture(1)?.plan_selection(capture(2)?, 7, None)?;
    let review = qc.installation_sequence(&select, 1, 0)?;
    assert_eq!(review["route"]["on_load"]["program_change"], 0);
    assert_eq!(review["route"]["via"]["h90_program"], 99);
    assert_eq!(review["max_creates"], 1);
    assert_eq!(review["writes_h90"], false);
    assert!(qc.installation_sequence(&select, 1, 1).is_err());
    assert!(qc.installation_sequence(&select, 2, 0).is_err());
    let different = capture(1)?.plan_selection(capture(2)?, 8, None)?;
    assert!(qc.installation_sequence(&different, 1, 0).is_err());
    let replaced = capture(1)?.plan_selection(capture(3)?, 7, None)?;
    assert!(qc.installation_sequence(&replaced, 1, 0).is_err());
    // A different MIDI value alone is insufficient. It may lead to an
    // ambiguous INIT entry. Selecting the load role again is also invalid.
    let alternate = via_capture(1, 5)?.plan_selection(via_capture(2, 5)?, 7, None)?;
    let init = paired_plan_via(1, 0, true, 5)?
        .installation_sequence(&alternate, 1, 0)
        .unwrap_err();
    assert!(init.to_string().contains("unique non-INIT"));
    assert!(
        paired_plan_via(6, 0, true, 5)?
            .installation_sequence(&alternate, 6, 0)
            .is_err()
    );
    assert!(
        paired_plan(1, 0, false)?
            .installation_sequence(&select, 1, 0)
            .is_err()
    );
    assert!(
        paired_plan(1, 1, true)?
            .installation_sequence(&select, 1, 0)
            .is_err()
    );
    let changed = paired_plan(2, 0, true)?.installation_sequence(&select, 2, 0)?;
    assert_ne!(review["install_id"], changed["install_id"]);
    Ok(())
}

fn for_role(slot: u8, index: usize, verified: bool) -> Result<WorkingPlan> {
    let plan = paired_plan(slot, index, verified)?.working(sample(3, 0)?)?;
    assert!(plan.review()["includes_midi_writes"] == false);
    let second = next(plan, 0)?;
    let third = next(second, 1)?;
    let finished = next(third, 2)?;
    assert_eq!(finished.review()["phase"], "inspect");
    Ok(finished)
}

#[test]
fn on_load_is_optional_requires_matching_role_and_never_uses_an_unrelated_slot() -> Result<()> {
    assert!(plan()?.on_load(1).is_err());
    assert!(for_role(2, 0, false)?.on_load(2).is_err());
    assert!(for_role(2, 0, true)?.on_load(3).is_err());
    assert!(for_role(2, 1, true)?.on_load(2).is_err());
    let initial = for_role(1, 0, true)?;
    let original_id = initial.review()["build_id"].as_str().unwrap().to_owned();
    assert!(initial.on_load(1)?.authorize(&original_id).is_err());
    let edit = for_role(1, 0, true)?.on_load(1)?;
    assert_eq!(edit.review()["request_count"], 1);
    assert_eq!(edit.review()["on_preset_load"]["program_change"], 0);
    let record = edit.record()?;
    let done = edit.replay(&record, |i| {
        let mut p = buffer(3)?;
        if i == 1 {
            p.midi_messages[0] = pc(0)
        }
        observation(12 + i as u64, true, p, 0)
    })?;
    assert_eq!(done.review()["midi_matches"], true);
    assert!(done.on_load(1).is_err());
    Ok(())
}

#[test]
fn on_load_requires_exact_bytes_and_stops_on_any_other_midi_or_grid_change() -> Result<()> {
    for fault in 0..8 {
        let edit = for_role(2, 0, true)?.on_load(2)?;
        let record = edit.record()?;
        let result = edit.replay(&record, |i| {
            let mut p = buffer(3)?;
            if i == 1 {
                p.midi_messages[0] = pc(1);
                match fault {
                    0 => p.midi_messages[0] = pc(0),
                    1 => p.midi_messages[1] = pc(1),
                    2 => p.midi_messages_general[0] = pc(0),
                    3 => p.midi_messages_general_v2[119] = pc(4),
                    4 => p.scene_labels[1] = "other".into(),
                    5 => p.midi_messages[0].channel += 1,
                    6 => p.midi_messages[0].param1 = 0,
                    _ => p.name = "Other".into(),
                }
            }
            observation(12 + i as u64, true, p, 0)
        });
        assert!(result.is_err(), "{fault}");
    }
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
    Occupied,
    Directory,
    Midi,
}

fn study_plan(linked: bool) -> Result<crate::source::QcPlan> {
    let mut source = buffer(3)?;
    source.name = "Reference".into();
    // Deliberately request several things that a model study cannot do.
    source.midi_messages[0] = pc(0);
    source.bypass[0].columns[0].scene_mode = Some(true);
    source.chains[0].models[0].params[0].param_values = vec![ParamValue::from_float(0.25); 8];
    if linked {
        source.chains[2].models[3] =
            Block::decode(source.chains[0].models[0].encode_to_vec().as_slice())?;
        source.bypass[2].columns[3].scene_mode = Some(false);
        source.chains[2].in_portid = 1;
        source.chains[2].out_portid = 19;
        source.chains[1].out_portid = 19;
    }
    let source = Source::draft(Some(&source.encode_to_vec()), None, None, None, None)?;
    Installer::source(&source, &Default::default(), None)?.qc_plan(
        capture(1)?,
        capture(2)?,
        7,
        Some("Experiment"),
    )
}

#[test]
fn insertion_journal_provides_defaults_only_before_settings() -> Result<()> {
    let first = plan()?;
    let id = first.review()["build_id"].as_str().unwrap().to_owned();
    let record = first.record()?;
    assert!(
        first
            .inspect_models(&id, &record, |_| unreachable!(), sample(8, 1)?)
            .is_err()
    );
    let models = next(plan()?, 0)?;
    let id = models.review()["build_id"].as_str().unwrap().to_owned();
    let record = models.record()?;
    let after = |n| sample(6 + n as u64, 1 + n as u8);
    assert!(
        next(plan()?, 0)?
            .inspect_models(&id, &record, after, sample(8, 3)?)
            .is_err()
    );
    let result = models.inspect_models(&id, &record, after, sample(8, 2)?)?;
    assert_eq!(result.report["journal_phase"], "models");
    assert_eq!(result.report["insertion_readbacks"], 1);
    assert_eq!(result.report["models"]["R1C1"]["model"], 1181);
    assert!(!result.defaults_yaml.contains("First"));
    Ok(())
}

#[test]
fn model_study_only_sends_ports_and_insertions_and_never_retries() -> Result<()> {
    use qc::wire::StudyLayout::*;
    let make = || study_plan(false)?.model_study(sample(3, 0)?, SingleRow);
    assert!(study_plan(false)?.working(sample(3, 0)?).is_err());
    assert!(
        study_plan(false)?
            .model_study(sample(3, 2)?, SingleRow)
            .is_err()
    );
    assert!(
        study_plan(false)?
            .model_study(sample(1, 0)?, SingleRow)
            .is_err()
    );
    assert!(
        study_plan(false)?
            .model_study(sample(3, 0)?, LinkedSerial)
            .is_err()
    );
    assert!(
        study_plan(true)?
            .model_study(sample(3, 0)?, SingleRow)
            .is_err()
    );
    let single = make()?;
    let id = single.review()["build_id"].as_str().unwrap().to_owned();
    let linked = study_plan(true)?.model_study(sample(3, 0)?, LinkedSerial)?;
    assert_eq!(linked.review()["model_requests"], 2);
    assert_eq!(linked.review()["port_requests"], 2);
    assert_eq!(
        linked.review()["changes"][0],
        json!({"operation":"ports","row":2,"input":7,"output":19})
    );
    assert_eq!(
        linked.review()["changes"][1],
        json!({"operation":"ports","row":0,"input":1,"output":16})
    );
    assert!(linked.authorize(&id).is_err());
    assert!(make()?.authorize("different").is_err());
    let mut mock = Device {
        study: true,
        ..Default::default()
    };
    let mut events = vec![];
    let report = build_working(&mut mock, single.authorize(&id)?, |step| {
        match step {
            WorkingStep::Before(_) => events.push(0),
            WorkingStep::Intent(n) => events.push(n * 2 - 1),
            WorkingStep::Readback(n, _) => events.push(n * 2),
        }
        Ok(())
    })?;
    assert_eq!(mock.writes, 2);
    assert_eq!(events, [0, 1, 2, 3, 4]);
    assert_eq!(report["phase"], "model_study");
    assert_eq!(report["midi_written"], false);
    assert_eq!(report["saved"], false);
    for (fault, count) in [
        (Fault::Before, 0),
        (Fault::ChangedDuringBackup, 0),
        (Fault::UnknownDelivery, 1),
        (Fault::Collateral, 1),
    ] {
        let mut mock = Device {
            study: true,
            fault,
            ..Default::default()
        };
        assert!(build_working(&mut mock, make()?.authorize(&id)?, |_| Ok(())).is_err());
        assert_eq!(mock.writes, count);
    }
    Ok(())
}

#[test]
fn model_study_requires_exact_independent_observation_before_export() -> Result<()> {
    use qc::wire::StudyLayout::SingleRow;
    let make = || study_plan(false)?.model_study(sample(3, 0)?, SingleRow);
    let plan = make()?;
    let id = plan.review()["build_id"].as_str().unwrap().to_owned();
    let record = serde_json::to_vec_pretty(plan.review())?;
    let read = |i| sample(i as u64 + 4, i as u8);
    for bad in [sample(6, 2)?, sample(7, 3)?, sample(7, 1)?] {
        assert!(make()?.verify(&id, &record, read, bad).is_err());
    }
    assert!(make()?.verify(&id, b"{}", read, sample(7, 2)?).is_err());
    assert!(
        make()?
            .verify(
                &id,
                &record,
                |i| if i == 1 { sample(5, 2) } else { read(i) },
                sample(7, 2)?
            )
            .is_err()
    );
    let mut bad = buffer(2)?;
    bad.chains[0].models[0].params[0].expression = Some(1);
    assert!(
        make()?
            .verify(
                &id,
                &record,
                |i| if i == 2 {
                    observation(6, true, Preset::decode(bad.encode_to_vec().as_slice())?, 0)
                } else {
                    read(i)
                },
                observation(7, true, Preset::decode(bad.encode_to_vec().as_slice())?, 0)?
            )
            .is_err()
    );
    let result = plan.verify(&id, &record, read, sample(7, 2)?)?;
    assert_eq!(
        result.report["models"]["R1C1"]["parameters_with_encoder"],
        json!([0])
    );
    assert_eq!(result.report["models"]["R1C1"]["bypass_encoder"], false);
    assert_eq!(result.report["source_reconstruction_verified"], false);
    let mut expected = buffer(2)?;
    expected.name = "Experiment".into();
    let draft = Source::from_yaml(result.defaults_yaml.as_bytes())?.build()?;
    assert_eq!(draft.files["qc-offline.pb"], expected.encode_to_vec());
    Ok(())
}

// Exercise all sixteen serial locations with the same synthetic model.
// No claim about the DSP capacity or availability of a physical target.
fn serial_buffer(writes: usize) -> Result<Preset> {
    let mut p = buffer(0)?;
    if writes >= 1 {
        p.chains[2].in_portid = 7;
        p.chains[2].out_portid = 19;
    }
    if writes >= 2 {
        p.chains[0].in_portid = 1;
        p.chains[0].out_portid = 16;
    }
    let amp = buffer(2)?.chains[0].models[0].encode_to_vec();
    for n in 0..writes.saturating_sub(2) {
        let (row, col) = (2 * (n / 8), n % 8);
        p.chains[row].models[col] = Block::decode(amp.as_slice())?;
        p.bypass[row].columns[col].scene_mode = Some(false);
    }
    Ok(p)
}

#[test]
fn linked_study_observes_every_serial_location_and_stops_at_a_late_failure() -> Result<()> {
    use qc::wire::StudyLayout::LinkedSerial;
    let make = || -> Result<_> {
        let mut grid = serial_buffer(18)?;
        grid.name = "Original".into();
        grid.chains[2].in_portid = 1;
        grid.midi_messages[0] = pc(0);
        let s = Source::draft(Some(&grid.encode_to_vec()), None, None, None, None)?;
        Installer::source(&s, &Default::default(), None)?
            .qc_plan(capture(1)?, capture(2)?, 7, Some("Study"))?
            .model_study(sample(3, 0)?, LinkedSerial)
    };
    let plan = make()?;
    let id = plan.review()["build_id"].as_str().unwrap().to_owned();
    let record = serde_json::to_vec_pretty(plan.review())?;
    assert_eq!(plan.review()["request_count"], 18);
    let mut mock = Device {
        linked: true,
        ..Default::default()
    };
    let mut checked = vec![];
    let result = build_working(&mut mock, make()?.authorize(&id)?, |step| {
        if let WorkingStep::Readback(n, _) = step {
            checked.push(n);
        }
        Ok(())
    })?;
    assert_eq!(mock.writes, 18);
    assert_eq!(checked, (1..=18).collect::<Vec<_>>());
    assert_eq!(result["saved"], false);
    assert_eq!(result["midi_written"], false);
    let read = |n| observation(4 + n as u64, n != 0, serial_buffer(n)?, 0);
    let last = || observation(23, true, serial_buffer(18)?, 0);
    let changed = |n| {
        let mut p = serial_buffer(n)?;
        if n == 11 {
            p.chains[2].in_portid = 1;
        }
        observation(4 + n as u64, n != 0, p, 0)
    };
    assert!(make()?.verify(&id, &record, changed, last()?).is_err());
    let mut later = serial_buffer(18)?;
    later.chains[0].models[7].params[0].param_values = vec![ParamValue::from_float(0.25); 8];
    assert!(
        make()?
            .verify(&id, &record, read, observation(23, true, later, 0)?)
            .is_err()
    );
    let out = plan.verify(&id, &record, read, last()?)?;
    assert_eq!(out.report["insertion_readbacks"], 16);
    assert_eq!(out.report["layout"], "linked_serial");
    assert_eq!(out.report["original_routing_verified"], false);
    let mut expected = serial_buffer(18)?;
    expected.name = "Study".into();
    let draft = Source::from_yaml(out.defaults_yaml.as_bytes())?.build()?;
    assert_eq!(draft.files["qc-offline.pb"], expected.encode_to_vec());
    let mut interrupted = Device {
        linked: true,
        fail_on: Some(12),
        ..Default::default()
    };
    assert!(build_working(&mut interrupted, make()?.authorize(&id)?, |_| Ok(())).is_err());
    assert_eq!(interrupted.writes, 12);
    Ok(())
}

mod ports;
mod tone;
mod vacant_selection;
mod verification;
#[derive(Default)]
struct Device {
    ports: bool,
    linked: bool,
    fail_on: Option<usize>,
    study: bool,
    input: VecDeque<[u8; 129]>,
    fault: Fault,
    writes: usize,
    observations: usize,
    load: Option<u8>,
    save: bool,
    leave: bool,
    select: Option<u8>,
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
            MODEL_REPO => reply.extend(bytes(26, &working_catalog())),
            POSITION if (self.leave || self.select.is_some()) && head.action == UPDATE => {
                self.writes += 1;
                assert_eq!(self.writes, 1);
                let mut expected = *b"\x1a\x05local\x20\x00\x28\x00";
                expected[8] = self.select.unwrap_or(0);
                assert_eq!(&raw[reply.len()..], &expected);
                if self.fault == Fault::UnknownDelivery {
                    anyhow::bail!("uncertain selection")
                }
                return Ok(());
            }
            FILE if self.save && head.action == 0 => {
                self.writes += 1;
                assert_eq!(self.writes, 1);
                assert_eq!(&raw[..3], &[8, 0, 16]);
                assert!(head.id > 0);
                assert_eq!(
                    &raw[reply.len()..],
                    b"\x18\x00\x22\x14\x0a\x05local\x20\x00\x3a\x09\x10\x07\x1a\x05Stage"
                );
                if self.fault == Fault::UnknownDelivery {
                    anyhow::bail!("delivery unknown")
                }
                return Ok(());
            }
            crate::qc::wire::MIDI_SETTINGS => {
                let program = self.load.expect("unexpected MIDI settings request");
                self.writes += 1;
                assert_eq!(self.writes, 1);
                assert_eq!(head.action, UPDATE);
                assert!(head.id > 0);
                // The wire command must have one load group, no source,
                // one PC and eleven empty entries. In particular a zero
                // program omits the value field, never the typed message.
                let mut raw_pc = vec![
                    8, 3, 16, 6, 24, 255, 255, 255, 255, 15, 32, 255, 255, 255, 255, 15,
                ];
                if program != 0 {
                    raw_pc.extend([40, program]);
                }
                let mut group = bytes(18, &raw_pc);
                for _ in 1..12 {
                    group.extend([18, 0]);
                }
                assert_eq!(&raw[reply.len()..], bytes(26, &bytes(10, &group)));
                if self.fault == Fault::UnknownDelivery {
                    anyhow::bail!("uncertain delivery")
                }
                return Ok(());
            }
            crate::qc::wire::GRID => {
                assert!(self.load.is_none());
                self.writes += 1;
                assert_eq!(head.action, UPDATE);
                if self.ports {
                    let (row, input) = match self.writes {
                        1 => (1, 0),
                        2 => (3, 0),
                        3 => (2, 1),
                        _ => panic!("extra port write"),
                    };
                    assert_eq!(
                        &raw[reply.len()..],
                        &[26, 8, 90, 6, 8, input, 16, 19, 112, row]
                    );
                } else if self.linked {
                    let body = &raw[reply.len()..];
                    match self.writes {
                        1 => assert_eq!(body, &[26, 8, 90, 6, 8, 7, 16, 19, 112, 2]),
                        2 => assert_eq!(body, &[26, 8, 90, 6, 8, 1, 16, 16, 112, 0]),
                        3..=18 => {
                            let i = (self.writes - 3) as u8;
                            assert_eq!(
                                body,
                                &[26, 11, 90, 9, 42, 5, 8, 157, 9, 40, i % 8, 112, 2 * (i / 8)]
                            );
                        }
                        _ => panic!("extra serial write"),
                    }
                    if self.fail_on == Some(self.writes) {
                        anyhow::bail!("delivery unknown");
                    }
                } else if self.study && self.writes == 2 {
                    // Explicit first column and row. Model 1181, no parameters.
                    assert_eq!(
                        &raw[reply.len()..],
                        &[26, 11, 90, 9, 42, 5, 8, 157, 9, 40, 0, 112, 0]
                    );
                } else {
                    assert_eq!(self.writes, 1);
                    assert_eq!(&raw[reply.len()..], &[26, 8, 90, 6, 8, 1, 16, 19, 112, 0]);
                }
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
                            } else if (self.leave || self.select.is_some()) && written {
                                self.select.unwrap_or(0)
                            } else {
                                7
                            },
                        ]);
                    }
                    SCENE => reply.extend([24, 0]),
                    DIRTY => reply.extend([
                        24,
                        u8::from(if self.select.is_some() {
                            self.fault == Fault::Collateral && written
                        } else if self.leave {
                            false
                        } else if self.save {
                            !written
                        } else {
                            self.ports || written || self.load.is_some()
                        }),
                    ]),
                    FILE => {
                        reply.extend([24, 0]);
                        let contents =
                            if self.select.is_some() && written && self.fault == Fault::Directory {
                                saved_listing(Fault::None)
                            } else if self.leave
                                || self.save && (written || self.fault == Fault::Occupied)
                            {
                                saved_listing(self.fault)
                            } else {
                                listing()
                            };
                        reply.extend(bytes(34, &contents));
                    }
                    PRESET => {
                        self.observations += 1;
                        let mut data = if let Some(destination) = self.select {
                            if written && destination == 0 {
                                prior()?
                            } else {
                                buffer(if written && self.fault == Fault::Occupied {
                                    2
                                } else {
                                    0
                                })?
                            }
                        } else if self.leave {
                            if written { prior()? } else { save_grid(false)? }
                        } else if self.save {
                            let mut p = save_grid(written)?;
                            if written && self.fault == Fault::Midi {
                                p.midi_messages[0] = pc(5);
                            }
                            p
                        } else if let Some(program) = self.load {
                            let mut p = buffer(3)?;
                            if written {
                                p.midi_messages[0] = pc(program.into())
                            }
                            p
                        } else if self.ports {
                            ports::grid(self.writes)?
                        } else if self.linked {
                            serial_buffer(self.writes)?
                        } else {
                            buffer(if self.study {
                                self.writes as u8
                            } else {
                                u8::from(written)
                            })?
                        };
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
fn only_one_load_update_even_if_delivery_or_readback_is_uncertain() -> Result<()> {
    use Fault::{Before, ChangedDuringBackup, Collateral, UnknownDelivery, WrongPointer};
    for (slot, fault) in [
        (1, Fault::None),
        (12, Fault::None),
        (12, Before),
        (1, ChangedDuringBackup),
        (12, UnknownDelivery),
        (12, WrongPointer),
        (1, Collateral),
    ] {
        let plan = for_role(slot, 0, true)?.on_load(slot)?;
        let id = plan.review()["build_id"].as_str().unwrap().to_string();
        let mut d = Device {
            load: Some(slot - 1),
            fault,
            ..Default::default()
        };
        let result = build_working(&mut d, plan.authorize(&id)?, |_| Ok(()));
        assert_eq!(result.is_ok(), fault == Fault::None, "{fault:?} {result:?}");
        assert_eq!(
            d.writes,
            usize::from(!matches!(fault, Before | ChangedDuringBackup))
        );
        if let Ok(report) = result {
            assert_eq!(report["midi_written"], true);
            assert_eq!(report["observed_on_load"]["channel"], 6);
            assert_eq!(report["observed_on_load"]["h90_program"], slot);
            assert_eq!(report["observed_on_load"]["program_change"], slot - 1);
            for key in [
                "physical_recall_verified",
                "direct_midi_send",
                "saved",
                "preset_switched",
            ] {
                assert_eq!(report[key], false);
            }
        }
    }
    Ok(())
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

fn saved_listing(fault: Fault) -> Vec<u8> {
    let mut dir = bytes(10, b"local");
    dir.extend(bytes(
        58,
        if fault == Fault::Directory {
            b"\x0a\x03alt\x1a\x05Prior"
        } else {
            b"\x0a\x03old\x1a\x05Prior"
        },
    ));
    for i in 1..256 {
        if i == 7 {
            dir.extend(bytes(58, b"\x0a\x03new\x1a\x05Stage"));
        } else {
            dir.extend([58, 0]);
        }
    }
    dir
}

fn save_grid(named: bool) -> Result<Preset> {
    let mut preset = buffer(3)?;
    if named {
        preset.name = "Stage".into();
    }
    preset.midi_messages[0] = pc(0);
    Ok(preset)
}

fn ready_plan() -> Result<WorkingPlan> {
    let edit = for_role(1, 0, true)?.on_load(1)?;
    let record = edit.record()?;
    edit.replay(&record, |i| {
        let p = if i == 0 {
            buffer(3)?
        } else {
            save_grid(false)?
        };
        observation(12 + i as u64, true, p, 0)
    })
}

#[test]
fn history_separates_working_changes_from_the_narrower_directory_interval() -> Result<()> {
    let mut source = prior()?;
    for tag in [
        &mut source.created_version,
        &mut source.modified_version,
        &mut source.oldest_compatible_version,
    ] {
        *tag = vec!["4.0.0".into()];
    }
    let mut changed = Preset::decode(source.encode_to_vec().as_slice())?;
    changed.modified_version = vec!["4.1.0".into()];
    changed.oldest_compatible_version = vec!["4.1.0".into()];
    changed.chains[2].output_control[0].params[0].param_values =
        vec![ParamValue::from_float(0.25); 8];
    let build = Source::draft(Some(&source.encode_to_vec()), None, None, None, None)?;
    let plan = Installer::source(&build, &Default::default(), None)?;
    let selected = |time, tag: bool, grid: &Preset| {
        let mut d = saved_listing(Fault::None);
        if tag {
            // An explicit false read-only flag changes only one raw record.
            let prefix = bytes(10, b"local").len();
            let end = prefix + 2 + d[prefix + 1] as usize;
            d[prefix + 1] += 3;
            d.splice(end..end, [0x98, 1, 0]);
        }
        make_capture(time, d, 0, "Prior", grid.encode_to_vec())
    };
    let other = || {
        make_capture(
            9,
            saved_listing(Fault::None),
            7,
            "Stage",
            save_grid(true)?.encode_to_vec(),
        )
    };
    let result = plan.qc_history(
        0,
        [
            selected(1, false, &source),
            other(),
            selected(12, true, &changed),
        ],
    )?;
    let first = &result["directory_change_intervals"][0];
    assert_eq!(first["changed_positions"], json!([0]));
    assert_eq!(first["after_us"], 9);
    assert_eq!(first["by_us"], 12);
    assert_eq!(result["other_positions_with_observed_changes"], json!([]));
    let delta = &result["working_observations"][1]["since_previous_selection"];
    assert_eq!(delta["after_us"], 1);
    assert_eq!(delta["comparison"]["classification"], "settings_changed");
    let differences = delta["comparison"]["differences"].as_array().unwrap();
    assert_eq!(differences.len(), 1);
    assert_eq!(differences[0]["control"]["unit"], "dB");
    assert_eq!(differences[0]["control"]["delta"], 13.);
    assert_eq!(result["setting_change_time_proven"], false);
    assert_eq!(result["firmware_update_proven"], false);
    let again = plan.qc_history(
        0,
        [
            selected(1, false, &source),
            selected(2, true, &source),
            selected(3, false, &source),
        ],
    )?;
    assert_eq!(
        again["directory_change_intervals"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        again["working_observations"][1]["from_source"]["classification"],
        "exact"
    );
    assert!(
        plan.qc_history(0, [selected(1, false, &source), other()])
            .is_err()
    );
    assert!(
        plan.qc_history(0, [selected(1, false, &source), selected(1, true, &source)])
            .is_err()
    );
    assert!(
        plan.qc_history(
            0,
            [
                selected(1, false, &source),
                make_capture(
                    2,
                    saved_listing(Fault::Directory),
                    0,
                    "Prior",
                    source.encode_to_vec()
                )
            ]
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn inventory_excludes_even_unused_collection_positions_and_unmarked_unknown_records() -> Result<()>
{
    use crate::h90;
    let target = |time, channel| -> Result<Qc> {
        let mut p = prior()?;
        p.midi_messages[0].channel = channel;
        let mut d = listing();
        // The last row has an extra unknown field but no title or key.
        d.pop();
        d.extend([2, 32, 1]);
        make_capture(time, d, 0, "Prior", p.encode_to_vec())
    };
    let mut grid = save_grid(true)?;
    grid.midi_messages[0].channel = 1;
    let voice = Source::draft(Some(&grid.encode_to_vec()), None, None, None, None)?;
    let program = |id: u8| -> Result<Vec<u8>> {
        let mut d = h90::source::Definition::read(&h90::source::tests::program(false, Some(id)))?;
        d.name = format!("Setting {id}");
        Ok(serde_json::to_vec(&Source::draft(
            None,
            Some(&d.encode()?),
            None,
            None,
            None,
        )?)?)
    };
    let manifest = json!({"format":"rigzen.collection","version":1,"channel":1,"first_pc":0,
        "presets":{"voice":{"file":"q.json","on_load_slot":1,"manual":{"scene":"G","slot":3}}},
        "programs":[{"slot":1,"file":"p.json"},{"slot":3,"file":"m.json"},{"slot":5,"file":"u.json"}]});
    let whole = Installer::collection(
        &serde_json::to_vec(&manifest)?,
        &Default::default(),
        |name| match name {
            "q.json" => Ok(serde_json::to_vec(&voice)?),
            "p.json" => program(1),
            "m.json" => program(3),
            "u.json" => program(5),
            _ => anyhow::bail!("unexpected file"),
        },
    )?;
    let playlist = h90::install::guarded_target()?;
    let inventory = whole.survey(&target(1, 1)?, &target(2, 1)?, &playlist)?;
    assert_eq!(inventory["h90"]["source_references_available"], true);
    let slots_by_source = inventory["h90"]["source_effect_references"]
        .as_object()
        .unwrap();
    assert_eq!(slots_by_source.len(), 3);
    for key in ["1", "3", "5"] {
        assert_eq!(
            slots_by_source[key],
            json!({"sides":["com.eventide.h9.room","empty"],"available":true,"missing":[]})
        );
    }
    assert_eq!(inventory["qc"]["unresolved_unmarked"], json!([255]));
    assert_eq!(inventory["qc"]["protected"], json!([0]));
    assert_eq!(
        inventory["qc"]["blank_records"].as_array().unwrap().len(),
        254
    );
    assert_eq!(
        inventory["h90"]["reserved_init_positions"],
        json!([1, 3, 5])
    );
    let slots = inventory["h90"]["unclaimed_init_by_sha256"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap()
        .as_array()
        .unwrap();
    assert_eq!(slots.len(), 95);
    assert!(
        slots
            .iter()
            .all(|s| ![1, 3, 5, 99].contains(&s.as_u64().unwrap()))
    );
    assert_eq!(inventory["detour"]["mapping"]["h90_program"], 99);
    assert_eq!(inventory["target_blockers"], json!([]));
    assert_eq!(inventory["device_write_allowed"], false);
    assert!(
        whole
            .survey(&target(2, 1)?, &target(1, 1)?, &playlist)
            .is_err()
    );
    assert!(
        whole
            .survey(&target(1, 1)?, &target(2, 2)?, &playlist)
            .is_err()
    );
    let different = whole.survey(&target(1, 6)?, &target(2, 6)?, &playlist)?;
    assert_eq!(
        different["target_blockers"],
        json!(["incompatible_qc_detour"])
    );
    Ok(())
}

#[test]
fn a_single_rig_review_requires_current_qc_evidence_before_either_device_changes() -> Result<()> {
    use crate::{
        h90::{
            self,
            install::{Policy, Staged, guarded_target},
        },
        source::{InstalledPrograms, Load, Manual, RigConfirmation, RigTargets},
    };
    let target = |time| -> Result<Qc> {
        let mut p = prior()?;
        p.midi_messages[0].channel = 1;
        make_capture(time, listing(), 0, "Prior", p.encode_to_vec())
    };
    let selection = |position| target(1)?.plan_selection(target(2)?, position, None);
    let mut grid = save_grid(true)?;
    grid.midi_messages[0].channel = 1;
    let first = h90::source::tests::program(false, None);
    let mut second = h90::source::Definition::read(&h90::source::tests::program(false, Some(11)))?;
    second.name = "Room two".into();
    let source = Source::draft(
        Some(&grid.encode_to_vec()),
        Some(&first),
        Some(&second.encode()?),
        Some(Load {
            channel: 1,
            slot: 1,
            first_pc: 0,
        }),
        Some(Manual {
            scene: 'G',
            slot: 3,
        }),
    )?;
    let installer = Installer::source(&source, &Default::default(), None)?;
    let playlist = guarded_target()?;
    let pin = playlist.inventory()?["init_candidates_by_sha256"]
        .as_object()
        .unwrap()
        .keys()
        .next()
        .unwrap()
        .clone();
    let policy = Policy {
        allowed: [1, 3].into(),
        init_sha256: Some(pin),
    };
    let plan = installer.h90_plan(&playlist, &policy)?;
    let staged = plan.stage(&playlist, plan.report()["plan_id"].as_str().unwrap())?;
    let review = |pos, allow| {
        installer.rig_plan(
            RigTargets {
                before: target(1)?,
                check: target(2)?,
                selection: selection(pos)?,
                position: 7,
                via: 0,
                allow_existing_sounds: allow,
            },
            &playlist,
            &policy,
            Staged {
                report: staged.report.clone(),
                programs: staged.programs.clone(),
            },
        )
    };
    assert!(review(8, true).is_err());
    let strict = review(7, false)?;
    assert_eq!(strict.review()["prior_matching_settings_observed"], true);
    assert_eq!(strict.review()["blocked_by_existing_sounds"], true);
    let confirmed = |id| RigConfirmation {
        rig_id: id,
        clean: true,
        muted: true,
        confirmed_pc_map: true,
    };
    assert!(
        strict
            .check_confirmation(&confirmed(strict.review()["rig_id"].as_str().unwrap()))
            .is_err()
    );
    let plan = review(7, true)?;
    let id = plan.review()["rig_id"].as_str().unwrap().to_owned();
    assert_ne!(strict.review()["rig_id"], id);
    assert!(plan.check_confirmation(&confirmed("changed")).is_err());
    assert!(
        plan.check_confirmation(&RigConfirmation {
            muted: false,
            ..confirmed(&id)
        })
        .is_err()
    );
    assert!(
        plan.check_confirmation(&RigConfirmation {
            clean: false,
            ..confirmed(&id)
        })
        .is_err()
    );
    assert!(
        plan.check_confirmation(&RigConfirmation {
            confirmed_pc_map: false,
            ..confirmed(&id)
        })
        .is_err()
    );
    // A late change to the starting preset must prevent even the first
    // H90 operation. A successful recheck still requires two role reads.
    assert!(
        plan.deliver(
            confirmed(&id),
            &capture(3)?,
            |_, _| panic!(),
            |_, _| panic!()
        )
        .is_err()
    );
    let (ready, saved, on_load, manual) =
        h90::install::paired_receiver(review(7, true)?, review(7, true)?, &target(3)?)?;
    let plan = |alias: Option<&str>| {
        installer.qc_plan_with_programs(
            target(1)?,
            target(2)?,
            7,
            alias,
            Some(InstalledPrograms {
                saved: &saved,
                on_load: &on_load,
                manual: Some(&manual),
            }),
        )
    };
    let full = plan(None)?;
    let actual = ready.qc_sequence(&full, &selection(7)?)?;
    assert_eq!(actual["route"]["on_load"]["program_change"], 0);
    assert_eq!(actual["route"]["manual"]["scene"], "G");
    assert_eq!(actual["route"]["via"]["h90_program"], 99);
    assert!(ready.qc_sequence(&full, &selection(8)?).is_err());
    assert!(
        ready
            .qc_sequence(&plan(Some("Renamed"))?, &selection(7)?)
            .is_err()
    );
    Ok(())
}

#[test]
fn manual_observations_require_the_same_preset_scene_and_an_ordered_change_of_program() -> Result<()>
{
    use crate::{
        h90,
        source::{InstalledPrograms, Load, Manual},
    };
    let raw = save_grid(true)?.encode_to_vec();
    let first = h90::source::tests::program(false, None);
    let mut second = h90::source::Definition::read(&h90::source::tests::program(false, Some(11)))?;
    second.name = "Alternate".into();
    let second = second.encode()?;
    let source = Source::draft(
        Some(&raw),
        Some(&first),
        Some(&second),
        Some(Load {
            channel: 6,
            first_pc: 0,
            slot: 1,
        }),
        Some(Manual {
            scene: 'F',
            slot: 3,
        }),
    )?;
    let (saved, load, manual) = h90::install::two_roles(&first, &second)?;
    let plan = Installer::source(&source, &Default::default(), None)?.qc_plan_with_programs(
        capture(1)?,
        capture(2)?,
        7,
        None,
        Some(InstalledPrograms {
            saved: &saved,
            on_load: &load,
            manual: Some(&manual),
        }),
    )?;
    let stored = plan.compare_stored_candidate(&raw)?;
    assert_eq!(stored["settings_match"], true);
    assert_eq!(stored["independent_origin_verified"], false);
    let mut changed = save_grid(true)?;
    changed.midi_messages[0] = pc(1);
    assert!(
        plan.compare_stored_candidate(&changed.encode_to_vec())
            .is_err()
    );
    let active = |t, scene| {
        scene_capture(
            t,
            saved_listing(Fault::None),
            7,
            "Stage",
            raw.clone(),
            scene,
            false,
        )
    };
    let sample = |t| active(t, 'F');
    let start = || plan.manual_anchor(active(20, 'A')?, &saved, &load);
    assert!(
        plan.manual_anchor(active(20, 'A')?, &saved, &manual)
            .is_err()
    );
    sample(21)?.check_read_window(20, 22)?;
    assert!(sample(21)?.check_read_window(22, 24).is_err());
    assert!(start()?.check_first(&sample(19)?).is_err());
    assert!(start()?.check_first(&active(21, 'B')?).is_err());
    assert!(
        start()?
            .check_first(&scene_capture(
                21,
                saved_listing(Fault::None),
                7,
                "Stage",
                raw.clone(),
                'F',
                true
            )?)
            .is_err()
    );
    assert!(
        start()?
            .check_first(&scene_capture(
                21,
                saved_listing(Fault::None),
                7,
                "Stage",
                changed.encode_to_vec(),
                'F',
                false
            )?)
            .is_err()
    );
    assert!(
        start()?
            .check_first(&scene_capture(
                21,
                saved_listing(Fault::Directory),
                7,
                "Stage",
                raw.clone(),
                'F',
                false
            )?)
            .is_err()
    );
    assert!(start()?.before(&sample(21)?, &manual, sample(22)?).is_err());
    let middle = || start()?.before(&sample(21)?, &load, sample(22)?);
    assert!(
        middle()?
            .after(&sample(22)?, &manual, &sample(24)?)
            .is_err()
    );
    assert!(middle()?.after(&sample(23)?, &load, &sample(24)?).is_err());
    assert!(
        middle()?
            .after(&sample(23)?, &manual, &active(24, 'A')?)
            .is_err()
    );
    let checked = middle()?.after(&sample(23)?, &manual, &sample(24)?)?;
    assert_eq!(checked["observed_program_change_on_same_scene"], true);
    assert_eq!(checked["selection_cause_proven"], false);
    assert_eq!(checked["hardware_acceptance_passed"], false);
    Ok(())
}

#[test]
fn qc_save_binds_the_full_journey_and_cannot_skip_pending_work() -> Result<()> {
    assert!(plan()?.save(None).is_err());
    assert!(for_role(1, 0, true)?.save(None).is_err());
    assert!(ready_plan()?.save(Some(2)).is_err());
    let standalone = ready_plan()?.save(None)?;
    let round_trip = ready_plan()?.save(Some(0))?;
    let id = round_trip.review()["save_id"].as_str().unwrap();
    assert!(standalone.authorize(id).is_err());
    assert!(round_trip.authorize("invalid").is_err());
    assert_eq!(round_trip.review()["on_load"]["program_change"], 0);
    assert_eq!(round_trip.expected_program(false)?, 99);
    assert_eq!(round_trip.expected_program(true)?, 1);
    let permit = round_trip.authorize(id)?;
    assert!(
        permit
            .require_source(&observation(13, true, save_grid(false)?, 0)?)
            .is_err()
    );
    assert!(
        permit
            .require_source(&observation(30, true, save_grid(false)?, 2)?)
            .is_err()
    );
    assert!(
        permit
            .require_source(&observation(30, false, save_grid(false)?, 0)?)
            .is_err()
    );
    let named = |t: u64, p: Preset, pos: u32| {
        make_capture(
            t,
            saved_listing(Fault::None),
            pos,
            &p.name,
            p.encode_to_vec(),
        )
    };
    let created = |t: u64, grid: Preset| crate::qc::wire::CreatedGrid {
        state: Observation {
            device: device(),
            observed_us: t,
            position: 7,
            active_scene: 0,
            dirty: false,
        },
        preset: grid.encode_to_vec(),
        listing: saved_listing(Fault::None),
        catalog: working_catalog(),
    };
    let after = created(20, save_grid(false)?);
    let mut bad = save_grid(false)?;
    bad.name = "Somewhere".into();
    assert!(permit.leave(&created(20, bad)).is_err());
    let mut bad = created(20, save_grid(false)?);
    bad.state.dirty = true;
    assert!(permit.leave(&bad).is_err());
    let mut bad = created(20, save_grid(false)?);
    bad.state.position = 1;
    assert!(permit.leave(&bad).is_err());
    let away = named(23, prior()?, 0)?;
    let recalled = named(28, save_grid(true)?, 7)?;
    assert!(
        standalone
            .authorize(standalone.review()["save_id"].as_str().unwrap())?
            .leave(&after)
            .is_err()
    );
    let out = permit.leave(&after)?;
    assert!(out.require_source(&after).is_err());
    assert!(out.require_source(&created(22, save_grid(true)?)).is_err());
    out.verify(&created(22, save_grid(false)?), &away)?;
    let back = permit.return_selection(&after, &away, named(24, prior()?, 0)?)?;
    back.verify_named(&named(25, prior()?, 0)?, &recalled)?;
    let report = round_trip.verify_recall(&after, &away, &recalled)?;
    assert_eq!(report["persisted_across_recall"], true);
    assert_eq!(report["independent_saved_bytes_verified"], false);
    let mut wrong = prior()?;
    wrong.midi_messages[0] = pc(0);
    assert!(
        permit
            .return_selection(&after, &named(23, wrong, 0)?, named(24, prior()?, 0)?)
            .is_err()
    );
    let mut changed = save_grid(true)?;
    changed.midi_messages[0] = pc(5);
    assert!(
        round_trip
            .verify_recall(&after, &away, &named(28, changed, 7)?)
            .is_err()
    );
    assert!(
        round_trip
            .verify_recall(&after, &away, &named(21, save_grid(true)?, 7)?)
            .is_err()
    );
    Ok(())
}

#[test]
fn save_sends_one_native_create_and_stops_on_any_uncertainty() -> Result<()> {
    use Fault::*;
    let plan = ready_plan()?.save(Some(0))?;
    for fault in [
        None,
        Before,
        Occupied,
        Backup,
        Intent,
        ChangedDuringBackup,
        UnknownDelivery,
        WrongPointer,
        Collateral,
        Midi,
        Directory,
        ReadbackLog,
    ] {
        let permit = plan.authorize(plan.review()["save_id"].as_str().unwrap())?;
        let mut d = Device {
            fault,
            save: true,
            ..Default::default()
        };
        let mut events = vec![];
        let result = save_working(&mut d, &permit, |step| {
            let event = match step {
                SaveStep::Before(_) => Backup,
                SaveStep::Intent => Intent,
                SaveStep::After(_) => ReadbackLog,
            };
            events.push(event);
            ensure!(fault != event, "journal failure");
            Ok(())
        });
        assert_eq!(result.is_ok(), fault == None, "{fault:?}: {result:?}");
        let sent = !matches!(
            fault,
            Before | Occupied | Backup | Intent | ChangedDuringBackup
        );
        assert_eq!(d.writes, usize::from(sent), "{fault:?}");
        if sent {
            assert!(events.starts_with(&[Backup, Intent]));
        }
        if let Ok(receipt) = result {
            assert_eq!(receipt["unrelated_records_unchanged"], 255);
            assert_eq!(receipt["working_settings_match"], true);
            assert_eq!(receipt["recall_checked"], false);
        }
    }
    Ok(())
}

#[test]
fn clean_creation_with_unrefreshed_title_can_only_leave_for_the_reviewed_position() -> Result<()> {
    use Fault::*;
    let plan = ready_plan()?.save(Some(0))?;
    let permit = plan.authorize(plan.review()["save_id"].as_str().unwrap())?;
    let after = crate::qc::wire::CreatedGrid {
        state: Observation {
            device: device(),
            observed_us: 20,
            position: 7,
            active_scene: 0,
            dirty: false,
        },
        preset: save_grid(false)?.encode_to_vec(),
        listing: saved_listing(None),
        catalog: working_catalog(),
    };
    let review = permit.leave(&after)?;
    for fault in [
        None,
        Before,
        Backup,
        Directory,
        ChangedDuringBackup,
        UnknownDelivery,
        WrongPointer,
        ReadbackLog,
        Collateral,
    ] {
        let mut device = Device {
            leave: true,
            fault,
            ..Default::default()
        };
        let result = leave_created(&mut device, &review, |step| {
            let event = match step {
                LeaveStep::Before(_) => Backup,
                LeaveStep::After(_) => ReadbackLog,
            };
            ensure!(fault != event, "journal error");
            Ok(())
        });
        assert_eq!(result.is_ok(), fault == None, "{fault:?} {result:?}");
        assert_eq!(
            device.writes,
            usize::from(!matches!(
                fault,
                Before | Backup | Directory | ChangedDuringBackup
            ))
        );
    }
    Ok(())
}
