use super::*;

fn param(values: [f32; 8], scene_mode: bool) -> preset::Param {
    preset::Param {
        expression: Some(0),
        expression_min: Some(0.),
        expression_max: Some(1.),
        scene_mode,
        param_values: values
            .into_iter()
            .map(|v| serde_json::from_value(json!({"float_value":v})).unwrap())
            .collect(),
        ..Default::default()
    }
}

fn block(hash: u32, n: usize) -> preset::Block {
    preset::Block {
        hash,
        params: (0..n).map(|_| param([0.25; 8], false)).collect(),
        notify_flag: Some(false),
        sidechain_sink_flag: Some(false),
        sidechain_source_flag: Some(false),
        ..Default::default()
    }
}

fn preset() -> preset::Preset {
    let mut p = preset::Preset {
        name: "Synthetic circuit".into(),
        volume: Some(0.8),
        pan: Some(0.5),
        tempo: Some(91),
        scene_tempo: vec![91; 8],
        default_scene: Some(2),
        scene_labels: SCENES
            .iter()
            .map(|letter| format!("Demo {letter}"))
            .collect(),
        scene_colors: (0..8).collect(),
        midi_messages: vec![MidiMessage::default(); 12],
        midi_messages_general: vec![MidiMessage::default(); 10],
        midi_messages_general_v2: vec![MidiMessage::default(); 120],
        stomp_mode_assignments: vec![Stomp {
            row: 0,
            column: 0,
            stomp_index: 0,
            kind: Some(0),
        }],
        stomp_is_momentary: BTreeMap::from([(0, false)]),
        stomp_labels: BTreeMap::from([(0, "Example".into())]),
        tempo_program_data: vec![block(77777, 1)],
        layout_code_1: vec![1],
        layout_code_2: vec![2],
        recompile_code_1: vec![1],
        recompile_code_2: vec![2],
        side_chain_follow_exists: Some(false),
        migration_flag: Some(false),
        created_version: vec!["4.0.0".into()],
        modified_version: vec!["4.0.0".into()],
        oldest_compatible_version: vec!["4.0.0".into()],
        ..Default::default()
    };
    for i in 0..4 {
        p.chains.push(preset::Chain {
            in_portid: i,
            out_portid: i + 1,
            models: (0..8).map(|_| block(0, 0)).collect(),
            input_control: vec![block(28000, 1)],
            output_control: vec![block(23000, 1)],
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
    let first = &mut p.chains[0];
    first.models[0] = block(1181, 5);
    first.models[0].params[1] = param([0., 1., 0., 1., 1., 1., 0., 1.], true);
    first.models[0].params[2] = param([0.125; 8], true);
    first.models[0].params[2].expression = Some(1);
    first.models[3] = block(24003, 10);
    first.split_control_points.push(Split { split: 1, mix: 3 });
    first.splitter.push(block(10002, 1));
    first.mixer.push(block(11000, 3));
    first.mix_bypass = flags(&[false; 8]);
    p.bypass[0].columns[0] = preset::Bypass {
        scene_mode: Some(true),
        scenes: flags(&[true, false, false, true, false, true, false, true]),
    };
    p.bypass[0].columns[3].scene_mode = Some(false);
    p.midi_messages[5] = MidiMessage {
        kind: 3,
        channel: 6,
        param1: u32::MAX,
        param2: u32::MAX,
        param3: 0,
    };
    p
}

pub(crate) fn grid() -> Vec<u8> {
    preset().encode_to_vec()
}

#[test]
fn omitted_program_zero_and_false_momentary_retain_their_table_entries() {
    let mut p = preset();
    let raw = p.encode_to_vec();
    let decoded = Definition::read(&raw).unwrap();
    assert_eq!(decoded.midi.on_load.len(), 1);
    assert_eq!(decoded.midi.on_load[&5].param3, 0);
    assert_eq!(decoded.stomps.momentary.get(&0), Some(&false));
    assert_eq!(decoded.encode().unwrap(), raw);
    p.midi_messages[5] = MidiMessage::default();
    let silent = Definition::read(&p.encode_to_vec()).unwrap();
    assert!(silent.midi.on_load.is_empty());
    assert_ne!(silent.encode().unwrap(), raw);
}

#[test]
fn never_drop_unknown_fields_private_text_or_unrepresented_empty_cell_data() {
    let mut raw = grid();
    raw.extend([0x1a, 3, b'x', b'y', b'z']); // synthetic personal metadata
    let def = Definition::read(&raw).unwrap();
    assert_eq!(grid(), def.encode().unwrap());
    assert!(!serde_json::to_string(&def).unwrap().contains("xyz"));
    raw.extend([0xa0, 0x06, 1]); // unknown top-level varint
    assert!(Definition::read(&raw).is_err());
    let mut p = preset();
    p.chains[0].models[2].notify_flag = Some(true);
    assert!(Definition::read(&p.encode_to_vec()).is_err());
    let mut p = preset();
    p.tempo_program_data[0].params[0].param_values[0] =
        serde_json::from_value(json!({"string_value":"opaque"})).unwrap();
    assert!(Definition::read(&p.encode_to_vec()).is_err());
}

#[test]
fn malformed_scene_tables_and_unresolved_stomp_targets_are_not_sources() {
    let mut p = preset();
    p.chains[0].models[0].params[1].scene_mode = false;
    assert!(Definition::read(&p.encode_to_vec()).is_err());
    let mut p = preset();
    p.chains[0].models[0].params[0].param_values.pop();
    assert!(Definition::read(&p.encode_to_vec()).is_err());
    let mut p = preset();
    p.stomp_mode_assignments[0].column = 7;
    assert!(Definition::read(&p.encode_to_vec()).is_err());
}

#[test]
fn explicit_pc_zero_survives_default_omission_but_duplicates_and_extensions_are_blocked() {
    let with_fields = |extra: &[u8]| {
        let mut data = grid();
        let span = edit::fields(&data, 0..data.len())
            .unwrap()
            .into_iter()
            .filter(|f| f.tag == 16)
            .nth(5)
            .unwrap()
            .body;
        assert_eq!(data[span.start - 1] as usize, span.len());
        data[span.start - 1] += extra.len() as u8;
        data.splice(span.end..span.end, extra.iter().copied());
        data
    };
    let def = Definition::read(&with_fields(&[40, 0])).unwrap();
    assert_eq!(def.midi.on_load[&5].kind, 3);
    assert_eq!(def.midi.on_load[&5].param3, 0);
    assert_eq!(def.encode().unwrap(), grid());
    for extra in [&[40, 0, 40, 0][..], &[48, 0], &[40, 255, 255, 255, 255, 31]] {
        assert!(Definition::read(&with_fields(extra)).is_err());
    }
}

#[test]
fn scene_boolean_scope_excludes_expression_assignments_and_unproven_switches() {
    let keys = |mut def: Definition| {
        let mut found = BTreeSet::new();
        def.visit_scene_states(|key, _, _, _, _| {
            found.insert(key.to_owned());
            Ok(())
        })
        .unwrap();
        found
    };
    let mut p = preset();
    let cell = &mut p.chains[0].models[0];
    cell.bypass_expression.push(Expression {
        expression: None,
        expression_min: None,
        expression_max: Some(1.),
    });
    assert_eq!(keys(Definition::read(&p.encode_to_vec()).unwrap()).len(), 2);
    p.chains[0].models[0].params[1].expression = Some(1);
    assert_eq!(
        keys(Definition::read(&p.encode_to_vec()).unwrap()),
        BTreeSet::from(["R1C1.bypass".to_owned()])
    );
    p.chains[0].models[0].bypass_expression[0].expression = Some(2);
    assert!(keys(Definition::read(&p.encode_to_vec()).unwrap()).is_empty());
    let mut block = block(1028, 5);
    for i in [0, 1, 3, 4] {
        block.params[i] = param([0., 1., 0., 1., 0., 1., 0., 1.], true);
    }
    p.chains[0].models[0] = block;
    let keys = keys(Definition::read(&p.encode_to_vec()).unwrap());
    assert!(keys.contains("R1C1.param[0]"));
    assert!(!keys.contains("R1C1.param[1]"));
    assert_eq!(keys.len(), 2);
}
