//! Generate a dual-amp example entirely from synthetic fields. Values are
//! chosen to illustrate source structure, not for audition or device use.
use super::*;

fn param(values: [f32; 8], scene_mode: bool) -> preset::Param {
    preset::Param {
        expression: Some(0),
        expression_min: Some(0.),
        expression_max: Some(1.),
        scene_mode,
        param_values: values
            .into_iter()
            .map(preset::ParamValue::from_float)
            .collect(),
        ..Default::default()
    }
}

fn block(hash: u32, count: usize) -> preset::Block {
    preset::Block {
        hash,
        params: (0..count).map(|_| param([0.; 8], false)).collect(),
        notify_flag: Some(false),
        sidechain_sink_flag: Some(false),
        sidechain_source_flag: Some(false),
        ..Default::default()
    }
}

pub(crate) fn example_preset() -> Result<Definition> {
    let version = || vec![crate::firmware::COROS.into()];
    let mut p = preset::Preset {
        name: "Split demo".into(),
        volume: Some(0.5),
        pan: Some(0.5),
        tempo: Some(96),
        scene_tempo: vec![96; 8],
        default_scene: Some(0),
        scene_labels: SCENES.iter().map(|s| format!("Demo {s}")).collect(),
        scene_colors: (0..8).collect(),
        midi_messages: vec![MidiMessage::default(); 12],
        midi_messages_general: vec![MidiMessage::default(); 10],
        midi_messages_general_v2: vec![MidiMessage::default(); 120],
        stomp_mode_assignments: vec![Stomp {
            row: 0,
            column: 1,
            stomp_index: 2,
            kind: Some(0),
        }],
        stomp_is_momentary: BTreeMap::from([(2, false)]),
        stomp_labels: BTreeMap::from([(2, "Drive".into())]),
        tempo_program_data: vec![block(25000, 24)],
        layout_code_1: vec![1],
        layout_code_2: vec![1],
        recompile_code_1: vec![1],
        recompile_code_2: vec![1],
        side_chain_follow_exists: Some(false),
        migration_flag: Some(false),
        created_version: version(),
        modified_version: version(),
        oldest_compatible_version: version(),
        ..Default::default()
    };
    // Active PC zero. An absent message has a different kind and channel.
    p.midi_messages[0] = MidiMessage {
        kind: 3,
        channel: 6,
        param1: u32::MAX,
        param2: u32::MAX,
        param3: 0,
    };
    for (in_portid, out_portid) in [(1, 16), (0, 0), (7, 19), (0, 0)] {
        p.chains.push(preset::Chain {
            in_portid,
            out_portid,
            models: (0..8).map(|_| block(0, 0)).collect(),
            input_control: vec![block(28000, 5)],
            output_control: vec![block(23000, 5)],
            ..Default::default()
        });
        p.bypass.push(preset::BypassRow {
            columns: (0..8)
                .map(|_| preset::Bypass {
                    scene_mode: None,
                    scenes: flags(&[false; 8]),
                })
                .collect(),
        });
    }
    p.chains[0]
        .split_control_points
        .push(Split { split: -1, mix: -1 });
    let branch = &mut p.chains[2];
    branch.split_control_points.push(Split { split: 1, mix: 5 });
    let mut simple = block(10002, 3);
    simple.params[0] = param([0.5; 8], false);
    branch.splitter.push(simple);
    let mut combined = block(10004, 8);
    combined.params[2] = param([0.5; 8], false);
    branch.combined_splitter.push(combined);
    branch.mixer.push(block(11000, 8));
    branch.split_bypass = flags(&[false; 8]);
    branch.mix_bypass = flags(&[false; 8]);
    for (row, col, id, count) in [
        (0, 1, 46, 5),
        (2, 2, 1181, 6),
        (3, 3, 1183, 10),
        (2, 7, 16005, 4),
    ] {
        p.chains[row].models[col] = block(id, count);
        p.bypass[row].columns[col].scene_mode = Some(false);
    }
    p.bypass[0].columns[1] = preset::Bypass {
        scene_mode: Some(true),
        scenes: flags(&[true, false, true, false, true, false, true, false]),
    };
    p.chains[2].models[2].params[1] = param([0., 0., 1., 1., 0., 0., 1., 1.], true);
    p.chains[3].models[3].params[1] = param([0., 0., 0., 0., 1., 1., 1., 1.], true);
    p.chains[2].models[7].params[0] = param([0.5, 0.5, 0.5, 0.5, 0.55, 0.55, 0.55, 0.55], true);
    Definition::read(&p.encode_to_vec())
}
