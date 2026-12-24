use super::*;
use crate::h90::builder::Object;

fn example() -> Result<NativeProgram> {
    let mut program =
        NativeProgram::decode(&Tone::parse(EXAMPLE.as_bytes())?.definition()?.encode()?)?;
    for effect in &mut program.effects {
        effect.assignments.clear();
        effect.payload = None;
        effect.code = 0;
        effect.label = "Synthetic".into();
    }
    program.effects[1].label = BOOK.thru.label.into();
    Ok(program)
}

fn objects(name: &str) -> Result<Vec<Object>> {
    let profiles: Value =
        serde_json::from_str(include_str!("../comparison/native_controls/profiles.json"))?;
    Ok(profiles["effects"][name]["controls"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| {
            Some(Object {
                name: row["saved"].as_str()?.into(),
                properties: vec![if row["kind"] == "integer" {
                    (0, 3, 0)
                } else {
                    (0, 1, 1.0_f32.to_bits())
                }],
            })
        })
        .collect())
}

fn local(target: &str, id: u8) -> Record {
    let mut data = [0; 32];
    data[2] = 3;
    data[4] = id;
    data[8..12].fill(255);
    data[13] = if id < 3 { 2 } else { 5 };
    data[20..24].copy_from_slice(&1_f32.to_le_bytes());
    data[28..].copy_from_slice(&1_f32.to_le_bytes());
    Record {
        target: target.into(),
        kind: u32::from(target.starts_with("tjknobs-knob")),
        data,
    }
}

fn roundtrip(program: &NativeProgram, names: [&str; 2]) -> Result<PortableProgram> {
    let source = PortableProgram::from_native(program, names)?;
    let report = source.report()?;
    let raw = crate::source::change_document(report["yaml"].as_str().unwrap().as_bytes())?;
    let reopened = PortableProgram::parse(&raw)?;
    assert!(reopened.compile()? == *program);
    let rehearsal = reopened.rehearse("replacement", "synthetic")?;
    assert_eq!(rehearsal["first"]["configuration_operations"], 1);
    assert_eq!(rehearsal["first"]["recall_matches"], true);
    assert_eq!(rehearsal["repeat"]["configuration_operations"], 0);
    assert_eq!(rehearsal["device_write_allowed"], false);
    Ok(reopened)
}

#[test]
fn vocal_shift_requires_all_saved_objects_but_never_fills_the_solo_buttons() -> Result<()> {
    let mut p = example()?;
    let names = ["VocalShift", "Thru"];
    p.effects[0].objects = objects(names[0])?;
    assert_eq!(p.effects[0].objects.len(), 33);
    let source = roundtrip(&p, names)?;
    for letter in ["A", "B", "C"] {
        let mut extra = p.clone();
        extra.effects[0].objects.push(Object {
            name: format!("Solo{letter}-obj"),
            properties: vec![(0, 3, 0)],
        });
        assert!(PortableProgram::from_native(&extra, names).is_err());
        assert!(
            source
                .revised(&[Adjustment {
                    at: "A".into(),
                    control: format!("Solo {letter}"),
                    value: json!(1),
                    scene: None,
                }])
                .is_err()
        );
    }
    p.effects[0].objects.pop();
    assert!(PortableProgram::from_native(&p, names).is_err());
    Ok(())
}

#[test]
fn mute_is_an_explicit_algorithm_and_requires_an_empty_effect() -> Result<()> {
    let mut p = example()?;
    let names = ["VocalShiftMIDI", "Mute"];
    p.effects[0].objects = objects(names[0])?;
    let mute = roundtrip(&p, names)?;
    let thru = roundtrip(&p, [names[0], "Thru"])?;
    let saved = mute.simulate_save("replacement", "slot")?;
    mute.verify_simulated_save("replacement", "slot", &saved)?;
    assert!(
        thru.verify_simulated_save("replacement", "slot", &saved)
            .is_err()
    );
    let mut wrong = p.clone();
    wrong.effects[1].label = "Custom".into();
    assert!(PortableProgram::from_native(&wrong, names).is_err());
    let report = mute.report()?;
    assert_eq!(report["editable_controls"]["B"], json!({}));
    let mut raw = report["definition"].clone();
    raw["b"]["algorithm"] = json!("Thru");
    assert!(PortableProgram::parse(&raw).is_err());
    assert!(!mute.matches_saved(&p.offline()?, [names[0], "Thru"])?);
    p.effects[1].assignments.push(local("alg-hotknob-obj", 2));
    assert!(PortableProgram::from_native(&p, names).is_err());
    p.effects[1].assignments.clear();
    p.effects[1].objects = objects("PolyFlex")?;
    assert!(PortableProgram::from_native(&p, names).is_err());
    Ok(())
}

#[test]
fn manual_flex_preserves_both_complete_records_and_rejects_other_sources() -> Result<()> {
    let mut p = example()?;
    let names = ["PolyFlex", "Thru"];
    p.effects[0].objects = objects(names[0])?;
    p.effects[0].assignments.push(local("alg-hotknob-obj", 2));
    for target in ["ManualFlexA-obj", "ManualFlexB-obj"] {
        let mut row = local(target, 0);
        row.data[2] = 4;
        p.effects[0].assignments.push(row);
    }
    let source = roundtrip(&p, names)?;
    let report = source.report()?;
    assert_eq!(
        report["controller_assignments"]["a.assignments"]["protected_records"],
        3
    );
    assert_eq!(
        report["definition"]["a"]["assignments"][1]["input"],
        "manual_flex"
    );
    for fault in 0..7 {
        let mut bad = p.clone();
        let records = &mut bad.effects[0].assignments;
        match fault {
            0 => {
                records.pop();
            }
            1 => records[1].data[4] = 1,
            2 => records[1].data[28] ^= 1,
            3 => records[1].target = "LevelA-obj".into(),
            4 => records[0].data[4] = 1,
            5 => records[1].kind = 1,
            _ => records[1].data[2] = 3,
        }
        assert!(
            PortableProgram::from_native(&bad, names).is_err(),
            "{fault}"
        );
    }
    Ok(())
}

fn preserved(spring: bool) -> Result<NativeProgram> {
    let mut p = example()?;
    if spring {
        p.effects[0].objects = objects("PolyFlex")?;
    }
    let effect = &mut p.effects[usize::from(spring)];
    let mut fields = json!({
        "preset_name":"Synthetic","version":"3","tsyn":false,"slow_mode":false,
        "bypt_normal":0,"bypa_normal":0.0,"preset_mix":0.5,"tmpv":120,
        "in1_sens":0.1,"in2_sens":0.1,"out1_sens":0.1,"out2_sens":0.1,"killdry":0.0
    });
    let records: &[(u8, u8)] = if spring {
        let model = BOOK.named("Spring").unwrap();
        effect.code = model.code;
        fields["algorithm_name"] = json!("Spring");
        fields["product_id"] = json!(model.product);
        for (key, &value) in &model.initial {
            fields[key] = json!(value);
        }
        fields["expression_pedal"] = json!(0);
        fields["tint_hot_switch"] = json!(0.125);
        fields["tspd_start_exp"] = json!(0.625);
        fields["tspd_end_exp"] = json!(0.375);
        &[(10, 4), (9, 4), (8, 4), (1, 3), (2, 1)]
    } else {
        effect.code = 5964548;
        effect.properties.get_mut(&4).unwrap().scalar = PropertyValue::Integer(1);
        fields["algorithm_name"] = json!("Tape Echo");
        fields["product_id"] = json!("com.eventide.h9.tapeecho");
        for key in [
            "mmix",
            "dmix",
            "dlya",
            "dlyb",
            "fbka",
            "fbkb",
            "satr",
            "wow_",
            "flut",
            "fltr",
            "repeat",
            "expression_pedal",
        ] {
            fields[key] = json!(0.25);
        }
        for key in ["mmix", "wow_", "flut"] {
            fields[format!("{key}_start_exp")] = json!(0.75);
            fields[format!("{key}_end_exp")] = json!(0.25);
        }
        effect.assignments.push(local("alg-hotknob-obj", 2));
        &[
            (10, 4),
            (9, 0),
            (8, 5),
            (8, 3),
            (8, 4),
            (7, 0),
            (6, 5),
            (1, 4),
            (2, 4),
            (3, 4),
            (4, 4),
        ]
    };
    for (knob, id) in records {
        effect
            .assignments
            .push(local(&format!("tjknobs-knob{knob}"), *id));
    }
    effect.payload = Some(serde_json::to_vec(&fields)?);
    Ok(p)
}

#[test]
fn preserved_tables_require_complete_fields_without_linking_independent_endpoints() -> Result<()> {
    for (spring, names, mirror) in [
        (true, ["PolyFlex", "Spring"], "tspd_end_exp"),
        (false, ["Tape Echo", "Thru"], "wow__start_exp"),
    ] {
        let p = preserved(spring)?;
        let index = usize::from(spring);
        let side = if spring { "B" } else { "A" };
        let source = roundtrip(&p, names)?;
        let report = source.report()?;
        let key = if spring {
            "b.assignments"
        } else {
            "a.assignments"
        };
        let assignments = &report["controller_assignments"][key];
        assert_eq!(
            assignments["protected_records"],
            p.effects[index].assignments.len()
        );
        assert_eq!(assignments["controls"], json!({}));
        assert!(report["editable_controls"][side].get("Mix").is_none());
        if spring {
            let change = Adjustment {
                at: side.into(),
                control: "Resonance".into(),
                value: json!(42),
                scene: None,
            };
            let next = source.revised(&[change])?;
            assert_eq!(source.working_changes(&next)?.len(), 1);
            assert!(next.compile()?.effects[index].assignments == p.effects[index].assignments);
        } else {
            assert_eq!(report["editable_controls"][side], json!({}));
        }
        for fault in 0..10 {
            let mut bad = p.clone();
            let effect = &mut bad.effects[index];
            let mut fields = Buffer::algorithm(effect.payload.as_deref().unwrap())?;
            match fault {
                0 => {
                    fields.remove(mirror);
                }
                1 => {
                    fields.insert(mirror.into(), json!(1.125));
                }
                2 => {
                    fields.insert("extra".into(), json!(0.5));
                }
                3 => {
                    fields.insert("tsyn".into(), json!(true));
                }
                4 => {
                    fields.insert("mmix".into(), json!(1));
                }
                5 => {
                    effect.assignments.pop();
                }
                6 => effect.assignments[0].data[4] = 0,
                7 => effect.code += 1,
                8 => {
                    effect.properties.get_mut(&4).unwrap().scalar =
                        PropertyValue::Integer(u32::from(spring))
                }
                _ => effect.assignments[1].target = "tjknobs-knob6".into(),
            }
            effect.payload = Some(serde_json::to_vec(&fields)?);
            assert!(
                PortableProgram::from_native(&bad, names).is_err(),
                "{key} {fault}"
            );
        }
    }
    Ok(())
}
