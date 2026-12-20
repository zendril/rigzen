use super::*;
use crate::{
    monitor::{Log, Recorder},
    qc::{MidiMessage, source::Definition, wire::Transport},
};

const MAP: &[u8] = b"format: rigzen.scene-map\nversion: 1\npreset: Neutral\nposition: 12\nscenes:\n  A: {slot: 42, name: Hall test}\n  B: {slot: 99, name: Existing}";

fn with_pc(order: u64, scene: char, pc: u32) -> Result<Qc> {
    let mut qc = sample(order, scene)?;
    let mut grid = Definition::read(qc.working_grid()?)?;
    grid.midi.general_v2.insert(
        119,
        MidiMessage {
            kind: 3,
            channel: 1,
            param1: u32::MAX,
            param2: u32::MAX,
            param3: pc,
        },
    );
    let bytes = grid.encode()?;
    qc.grid_sha256 = digest(&bytes);
    qc.snapshot = Qc::historical(&bytes)?.snapshot;
    Ok(qc)
}

fn monitor(messages: &[&[u8]]) -> Result<Log> {
    let mut recorder = Recorder::new(20)?;
    for (i, bytes) in messages.iter().enumerate() {
        recorder.receive(21 + i as u64, bytes);
    }
    recorder.finish()
}

#[test]
fn slot_99_and_scene_b_need_independent_qc_midi_and_h90_observations() -> Result<()> {
    let (target, hall) = Playlist::scene_test_samples()?;
    let refs = std::slice::from_ref(&hall);
    let original = with_pc(1, 'A', 98)?;
    let before = with_pc(2, 'A', 98)?;
    let selected = with_pc(3, 'B', 98)?;
    let guard = with_pc(4, 'B', 98)?;
    let last = with_pc(5, 'B', 98)?;
    let steps = [&before, &selected, &guard, &last];
    let map = SceneMap::parse(MAP)?;
    let plan = map.plan_for(
        &original,
        &hall,
        refs,
        Some('B'),
        Isolation::default(),
        Some(NativeProbe::new("Exact port", true)?),
    )?;
    assert_eq!(plan.review()["configured_v2_index"], 119);
    assert_eq!(plan.review()["qc_scene_requests"], 0);
    assert_eq!(plan.review()["h90_program_changes"], 0);
    assert_eq!(plan.review()["program_change"], 98);
    assert!(plan.selection().is_none());
    assert!(
        map.plan_with_references(&original, &hall, refs, Some('B'), Isolation::default())
            .is_err()
    );
    let pc = monitor(&[&[0xc0, 98]])?;
    let receipt = plan.native_result(&hall, steps, &target, &pc)?;
    assert_eq!(receipt["single_matching_pc_and_transition"], true);
    assert_eq!(receipt["h90_changed_to_target"], true);
    assert_eq!(receipt["din_path_verified"], false);
    assert_eq!(receipt["native_midi_cause_verified"], false);
    assert!(!receipt.to_string().contains("Exact port"));
    let mut shifted = Recorder::new(20)?;
    shifted.receive(22, &[0xc0, 98]);
    let retimed = plan.native_result(&hall, steps, &target, &shifted.finish()?)?;
    assert_eq!(retimed["midi_observation"], receipt["midi_observation"]);
    assert_ne!(retimed["observation_sha256"], receipt["observation_sha256"]);
    let unchanged = plan.native_result(&hall, steps, &hall, &pc)?;
    assert_eq!(unchanged["single_matching_pc_and_transition"], false);
    assert_eq!(unchanged["h90_changed_to_target"], false);
    for noisy in [
        monitor(&[])?,
        monitor(&[&[0xc1, 98]])?,
        monitor(&[&[0xc0, 97]])?,
        monitor(&[&[0xc0, 98], &[0xc0, 98]])?,
        monitor(&[&[0xc0, 98], &[0xc1, 98]])?,
        monitor(&[&[0xc0, 98], &[0xb0, 1, 2]])?,
        monitor(&[&[0xb0, 32, 0], &[0xc0, 98]])?,
    ] {
        let receipt = plan.native_result(&hall, steps, &target, &noisy)?;
        assert_eq!(receipt["h90_changed_to_target"], true);
        assert_eq!(receipt["single_matching_pc_and_transition"], false);
    }
    let wrong = with_pc(6, 'A', 98)?;
    let changed = with_pc(6, 'B', 97)?;
    let mut collateral = with_pc(6, 'B', 98)?;
    collateral.state.binding.as_mut().unwrap().records[4] = digest(b"unrelated edit");
    let mut incomplete = with_pc(6, 'B', 98)?;
    incomplete.state.binding.as_mut().unwrap().records.clear();
    for samples in [
        [&original, &selected, &guard, &last],
        [&before, &selected, &selected, &last],
        [&before, &guard, &selected, &last],
        [&before, &selected, &guard, &wrong],
        [&before, &selected, &guard, &changed],
        [&before, &selected, &guard, &collateral],
        [&before, &selected, &guard, &incomplete],
    ] {
        assert!(plan.native_result(&hall, samples, &target, &pc).is_err());
    }
    assert!(plan.native_result(&target, steps, &target, &pc).is_err());
    let altered = crate::h90::install::guarded_target()?;
    assert!(plan.native_result(&hall, steps, &altered, &pc).is_err());
    let invalid = serde_json::from_value(json!({
        "schema":1,"duration_ms":20000,"events":[{"kind":"program_change","at_ms":20000,"channel":1,"program":98}]
    }))?;
    assert!(plan.native_result(&hall, steps, &target, &invalid).is_err());
    Ok(())
}

struct NoDevice;
impl Transport for NoDevice {
    fn send(&mut self, _: &[u8; 129]) -> Result<()> {
        panic!("unexpected QC send")
    }
    fn receive(&mut self, _: std::time::Duration) -> Result<Option<[u8; 129]>> {
        panic!("unexpected QC read")
    }
}

#[test]
fn native_approvals_are_bound_to_input_trigger_and_different_endpoints() -> Result<()> {
    let (target, hall) = Playlist::scene_test_samples()?;
    let refs = std::slice::from_ref(&hall);
    let qc = sample(1, 'A')?;
    let map = SceneMap::parse(MAP)?;
    let plan = |name, physical| {
        map.plan_for(
            &qc,
            &hall,
            refs,
            Some('B'),
            Isolation::default(),
            Some(NativeProbe::new(name, physical)?),
        )
    };
    let physical = plan("Exact", true)?;
    let id = physical.review()["plan_id"].as_str().unwrap();
    let alternate = plan("EXACT", true)?;
    let host = map.plan_with_references(&qc, &hall, refs, Some('B'), Isolation::default())?;
    assert!(alternate.approve(id, true, true, true).is_err());
    assert!(plan("Exact", false)?.approve(id, true, true, true).is_err());
    assert!(host.approve(id, true, true, true).is_err());
    let permit = physical.approve(id, true, true, true)?;
    assert!(
        permit
            .observe_native_scene(
                &mut NoDevice,
                "EXACT",
                |_| panic!("unexpected prompt"),
                |_, _| panic!("unexpected recording")
            )
            .is_err()
    );
    assert!(physical.approve(id, true, true, true).is_err());
    let permit = alternate.approve(
        alternate.review()["plan_id"].as_str().unwrap(),
        true,
        true,
        true,
    )?;
    assert!(
        crate::qc::wire::select_mapped_scene(&mut NoDevice, permit, |_, _| panic!(
            "unexpected recording"
        ))
        .is_err()
    );
    let permit = host.approve(host.review()["plan_id"].as_str().unwrap(), true, true, true)?;
    assert!(
        permit
            .observe_native_scene(
                &mut NoDevice,
                "Exact",
                |_| panic!("unexpected prompt"),
                |_, _| panic!("unexpected recording")
            )
            .is_err()
    );
    for (pedal, scene) in [(&hall, Some('A')), (&hall, None), (&target, Some('B'))] {
        assert!(
            map.plan_for(
                &qc,
                pedal,
                refs,
                scene,
                Isolation::default(),
                Some(NativeProbe::new("Exact", false)?)
            )
            .is_err()
        );
    }
    Ok(())
}
