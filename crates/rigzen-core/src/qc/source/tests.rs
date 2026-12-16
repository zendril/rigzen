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

pub(crate) fn neutral_grid() -> Result<Vec<u8>> {
    let mut d = Definition::read(&install_grid("Neutral"))?;
    d.default_scene = 'A';
    d.firmware.created = crate::firmware::COROS.into();
    d.firmware.modified = crate::firmware::COROS.into();
    d.firmware.oldest_compatible = crate::firmware::COROS.into();
    for r in &mut d.rows {
        r.input_port = 0;
        r.output_port = 0;
        r.split_points.clear();
        r.cells.fill(None);
    }
    d.stomps.assignments.clear();
    d.stomps.labels.clear();
    d.stomps.momentary.clear();
    d.midi.on_load.clear();
    d.encode()
}

/// A complete positional catalog fixture for the installation engines.
/// Use zeroes for discrete selectors, leaving the original scene changes.
pub(crate) fn install_grid(name: &str) -> Vec<u8> {
    let mut p = preset();
    p.name = name.to_string();
    p.tempo_program_data = vec![block(25000, 24)];
    let fixed = |id, n| {
        let mut b = block(id, n);
        for p in &mut b.params {
            *p = param([0.; 8], false);
        }
        b
    };
    for r in &mut p.chains {
        r.input_control = vec![fixed(28000, 5)];
        r.output_control = vec![fixed(23000, 5)];
    }
    let r = &mut p.chains[0];
    for model in r.models.iter_mut().filter(|m| m.hash != 0) {
        model.params.push(param([0.; 8], false));
    }
    r.splitter = vec![fixed(10002, 3)];
    r.mixer = vec![fixed(11000, 8)];
    p.encode_to_vec()
}

#[test]
fn protected_native_shapes_are_part_of_the_profile_but_never_a_source_migration() -> Result<()> {
    use crate::source::{Installer, Source};
    let original = install_grid("Verify");
    for (case, path) in [
        ("tempo", "tempo.parameter_count"),
        ("extra", "R1C1.parameter_count"),
        ("state", "R1C1.param[5]"),
        ("tail", "R1C1.param[5]"),
        ("role", "R1.input.unexpected_model"),
    ] {
        let mut q = preset::Preset::decode(original.as_slice())?;
        match case {
            "tempo" => {
                q.tempo_program_data[0].params.pop();
            }
            "extra" => q.chains[0].models[0].params.push(param([0.; 8], false)),
            "state" => q.chains[0].models[0].params[5].scene_mode = true,
            "tail" => q.chains[0].models[0].params[5] = param([0.25; 8], false),
            _ => q.chains[0].input_control[0].hash = 23000,
        }
        let raw = q.encode_to_vec();
        let source = Source::draft(Some(&raw), None, None, None, None)?;
        assert_eq!(source.build()?.files["qc-offline.pb"], raw);
        let target = Default::default();
        assert!(Installer::source(&source, &target, None).is_err(), "{case}");
        let info = json!(source.session(false)?.compatibility(&target));
        assert!(
            info["sections"]["qc"]["layout_gaps"][0]
                .as_str()
                .unwrap()
                .starts_with(path),
            "{case}: {info}"
        );
    }
    Ok(())
}

#[test]
fn migration_keeps_provenance_changes_separate_from_a_real_parameter_or_midi_change() -> Result<()>
{
    let source =
        crate::source::Source::draft(Some(&install_grid("Control")), None, None, None, None)?;
    let plan = crate::source::Installer::source(&source, &Default::default(), None)?;
    let mut observed = preset::Preset::decode(install_grid("Control").as_slice())?;
    let review = |p: &preset::Preset| plan.qc_migration(&p.encode_to_vec());
    assert_eq!(review(&observed)?["classification"], "exact");
    observed.modified_version = vec!["4.1.0".into()];
    observed.oldest_compatible_version = vec!["4.1.0".into()];
    let checked = review(&observed)?;
    assert_eq!(checked["classification"], "version_tags_only");
    assert_eq!(checked["exact_match"], false);
    observed.midi_messages[5] = MidiMessage::default();
    let delta = review(&observed)?;
    assert_eq!(delta["classification"], "settings_changed");
    assert_eq!(delta["difference_count_excluding_version_tags"], 1);
    assert_eq!(delta["differences"][0]["path"], "/qc/midi/on_load/5");
    observed.modified_version = vec!["4.2.0".into()];
    assert_eq!(
        review(&observed)?["classification"],
        "incompatible_provenance"
    );
    Ok(())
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
        def.visit_states(|key, _, _, scene, _| {
            if scene.is_some() {
                found.insert(key.to_owned());
            }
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

fn stereo_test_preset() -> preset::Preset {
    let mut p = preset();
    let mut cabinet = block(32078, 32);
    for idx in [0, 6, 7, 8, 14, 15, 24, 26, 28] {
        cabinet.params[idx] = param([0.; 8], false);
    }
    cabinet.params[23] = param([0.5; 8], false);
    for (idx, label) in [(1, "Demo near"), (9, "Demo far"), (29, ""), (30, "")] {
        for x in &mut cabinet.params[idx].param_values {
            *x = serde_json::from_value(json!({"string_value":label})).unwrap();
        }
    }
    p.chains[1].models[2] = cabinet;
    p.bypass[1].columns[2].scene_mode = Some(false);
    p
}

#[test]
fn shared_state_rebuild_preserves_stereo_mics_levels_balance_and_assignments() {
    use crate::source::Source;
    let mut p = stereo_test_preset();
    let source = Source::draft(Some(&p.encode_to_vec()), None, None, None, None).unwrap();
    let session = source.session(false).unwrap();
    let mut doc: Value =
        serde_json::from_slice(&session.shared_states(Some("R2C3")).unwrap()).unwrap();
    assert_eq!(doc["format"], "rigzen.shared-states");
    let expected = [
        "R2C3.bypass",
        "R2C3.param[0]",
        "R2C3.param[6]",
        "R2C3.param[8]",
        "R2C3.param[14]",
    ];
    let mut seen = vec![];
    for row in doc["controls"].as_array_mut().unwrap() {
        assert_eq!(row["model"], 32078);
        assert_eq!(row["scene"], Value::Null);
        assert_eq!(row["base"], false);
        seen.push(row["address"].as_str().unwrap().to_owned());
        row["value"] = json!(true);
    }
    assert_eq!(seen, expected);
    let bytes = serde_json::to_vec(&doc).unwrap();
    let review = session.plan_document(&bytes).unwrap();
    assert_eq!(review["changes"], 5);
    assert_eq!(review["intent"], "rigzen.shared-states");
    let edited = session
        .apply_document(&bytes, review["plan_id"].as_str().unwrap())
        .unwrap();
    for idx in [0, 6, 8, 14] {
        p.chains[1].models[2].params[idx] = param([1.; 8], false);
    }
    p.bypass[1].columns[2].scenes = flags(&[true; 8]);
    let result = Source::parse(&edited).unwrap();
    let rebuilt = result.build().unwrap();
    assert_eq!(rebuilt.files["qc-offline.pb"], p.encode_to_vec());
    assert!(
        result
            .session(false)
            .unwrap()
            .plan_document(&bytes)
            .is_err()
    );
    for (field, change) in [
        ("/format", json!("rigzen.scene-states")),
        ("/controls/0/scene", json!("A")),
        ("/controls/0/address", json!("R1C1.bypass")),
        ("/controls/1/address", json!("R2C3.param[7]")),
        ("/controls/2/address", json!("R2C3.param[2]")),
        ("/controls/2/value", json!(1)),
    ] {
        let mut bad = doc.clone();
        *bad.pointer_mut(field).unwrap() = change;
        assert!(
            session
                .plan_document(&serde_json::to_vec(&bad).unwrap())
                .is_err(),
            "{field}"
        );
    }
}

#[test]
fn shared_states_refuse_stomp_bypass_unknown_layouts_and_expression_controls() {
    use crate::source::Source;
    let mut p = stereo_test_preset();
    p.stomp_mode_assignments[0].row = 1;
    p.stomp_mode_assignments[0].column = 2;
    p.chains[1].models[2].params[6].expression = Some(1);
    p.chains[0].models[3].params.pop();
    let session = Source::draft(Some(&p.encode_to_vec()), None, None, None, None)
        .unwrap()
        .session(false)
        .unwrap();
    assert_eq!(
        session.qc_patch(None).unwrap()["coverage"]["shared_state_proposals"],
        json!(["R2C3.param[0]", "R2C3.param[14]", "R2C3.param[8]"])
    );
    assert!(session.shared_states(Some("R1C4")).is_err());
    assert!(session.shared_states(Some("R1C1")).is_err());
    assert!(session.scene_states(Some("R2C3"), None).is_err());
}
