use super::*;

pub(super) fn effect(code: u32) -> Result<Effect> {
    Ok(Effect {
        code,
        label: "Synthetic".into(),
        properties: properties(false, &Overrides::new())?,
        assignments: vec![],
        payload: None,
        objects: vec![],
    })
}

pub(super) fn readback(side: Effect) -> Result<Effect> {
    let program = NativeProgram {
        name: "Synthetic".into(),
        routing: "parallel".into(),
        program: properties(true, &Overrides::new())?,
        targets: targets(),
        effects: [effect(BOOK.thru.code)?, side],
    };
    let data = program.offline()?;
    let decoded = crate::h90::parse_native(&data)?;
    Effect::read(&decoded, 1)
}

fn row(name: &str, value: f32) -> Object {
    Object {
        name: name.into(),
        properties: vec![(0, 1, value.to_bits())],
    }
}

#[test]
fn every_extra_binding_uses_an_independent_display_domain_and_round_trips() -> Result<()> {
    let _: Value = crate::source::change_document(include_bytes!("native_controls.json"))?;
    for (name, profile) in PROFILES.iter() {
        if matches!(profile, Profile::Preserved { .. }) {
            continue;
        }
        assert!(BOOK.named(name).is_none());
        let display = &DISPLAY[name];
        let (codes, keys) = match profile {
            Profile::Preserved { .. } => unreachable!(),
            Profile::Objects { codes, objects, .. } => (codes, objects),
            Profile::Json { codes, fields, .. } => (codes, fields),
        };
        assert!(!codes.is_empty());
        if keys.is_empty() {
            assert!(
                matches!(profile, Profile::Objects { independent,.. } if !independent.is_empty())
            );
            continue;
        }
        assert_eq!(keys.values().collect::<BTreeSet<_>>().len(), keys.len());
        let mut side = effect(codes[0])?;
        let mut starts = json!({"algorithm_name":name});
        for (label, key) in keys {
            let range = Range::Display(&display.controls[label]);
            let [min, max] = range.endpoints();
            assert!(min < max && range.accepts(min) && range.accepts(max));
            assert!(!range.accepts(f64::NAN));
            assert!(!range.accepts(max + 1.));
            match profile {
                Profile::Preserved { .. } => unreachable!(),
                Profile::Objects { .. } => {
                    assert!(key.ends_with("-obj"));
                    side.objects.push(row(key, min as f32));
                }
                Profile::Json { .. } => starts[key] = json!(min),
            }
        }
        let bindings = match profile {
            Profile::Preserved { .. } => unreachable!(),
            Profile::Objects { .. } => {
                side.objects.reverse();
                let group = ControlGroup {
                    name: "Test".into(),
                    objects: keys.values().cloned().collect(),
                };
                objects(name, &side, &[group])
            }
            Profile::Json {
                product, version, ..
            } => {
                starts["product_id"] = json!(product);
                starts["version"] = json!(version);
                side.payload = Some(serde_json::to_vec(&starts)?);
                payload_controls(name, 'B', &side, side.payload.as_deref().unwrap()).unwrap()
            }
        };
        assert_eq!(keys.len(), bindings.len(), "{name}");
        for (label, control) in &bindings {
            let value = control.range.endpoints()[1];
            let next = control.value(&ControlValue::Number(value))?;
            assert!(
                control
                    .value(&ControlValue::Label(value.to_string()))
                    .is_err()
            );
            assert!(control.value(&ControlValue::Number(value + 1.)).is_err());
            let prior = side.clone();
            control.apply(&mut side, next)?;
            assert!(side != prior, "{name}.{label}");
        }
        assert!(readback(side.clone())? == side, "{name}");
    }
    Ok(())
}

#[test]
fn preserved_json_uses_one_numeric_token_and_requires_a_complete_profile() -> Result<()> {
    let (lib, _) = super::super::tests::samples()?;
    let bank: Bank =
        serde_json::from_value(json!({"algorithm":"MicroPitch","controls":{"Pitch A":23.5}}))?;
    let input = r#"{"algorithm_name":"MicroPitch", "product_id":"com.eventide.h9.micropitch", "version":"3",
"other":1.23000000000045678, "pcha":   21.750000  , "pchb":8.5}"#;
    let mut original = effect(6095873)?;
    original.payload = Some(input.as_bytes().to_vec());
    let mut changed = original.clone();
    controls(&mut changed, 'B', &bank, &lib.profile)?;
    assert_eq!(
        changed.payload.as_deref().unwrap(),
        input.replace("21.750000", "23.5").as_bytes()
    );
    assert!(readback(changed.clone())? == changed);
    let mut repeat = changed.clone();
    controls(&mut repeat, 'B', &bank, &lib.profile)?;
    assert!(repeat == changed);
    for (from, to) in [
        ("21.750000", "1"),
        ("21.750000", "false"),
        ("21.750000", "51.0"),
        ("pcha", r#"p\u0063ha"#),
        ("pcha", "other"),
        ("pcha", "PCHA"),
        ("version", "Version"),
        ("21.750000", r#"21.750000,"tsyn":true"#),
        ("micropitch", "another"),
        ("MicroPitch", "Other"),
        ("21.750000", r#"21.750000,"pcha_start_exp":0.2"#),
        ("21.750000", r#"21.750000,"pcha_denormalized_pretaper":8.7"#),
        ("21.750000", r#"21.750000,"p\u0063ha":4.2"#),
        ("21.750000", r#"21.750000,"other_data":{"pcha":1.2}"#),
    ] {
        let mut invalid = original.clone();
        invalid.payload = Some(input.replace(from, to).into_bytes());
        assert!(
            controls(&mut invalid, 'B', &bank, &lib.profile).is_err(),
            "{to}"
        );
    }
    {
        let mut blocked = original.clone();
        blocked.code += 1;
        assert!(controls(&mut blocked, 'B', &bank, &lib.profile).is_err());
        blocked.code -= 1;
        blocked.properties.get_mut(&4).unwrap().scalar = PropertyValue::Integer(1);
        assert!(controls(&mut blocked, 'B', &bank, &lib.profile).is_err());
    }
    for bad in [
        json!({"Pitch A":10,"Pitch B":-23}),
        json!({"Mod Rate":2.0}),
        json!({"Pitch A":51}),
        json!({"Pitch A": "25 cents"}),
    ] {
        let mut untouched = original.clone();
        let group = serde_json::from_value(json!({"algorithm":"MicroPitch","controls":bad}))?;
        assert!(controls(&mut untouched, 'B', &group, &lib.profile).is_err());
        assert!(untouched == original);
    }
    Ok(())
}

#[test]
fn one_expression_mapping_must_match_the_payload_and_the_correct_side() -> Result<()> {
    let mut source = effect(5964801)?;
    let payload=br#"{"algorithm_name":"Mod Delay","product_id":"com.eventide.h9.moddelay","version":"3","dlya":600.0,"dmix":25.0,"dmix_start_exp":0.25,"dmix_end_exp":0.75}"#;
    source.payload = Some(payload.to_vec());
    let mut data = [0u8; 32];
    data[..16].copy_from_slice(&[0, 0, 3, 0, 1, 0, 0, 0, 255, 255, 255, 255, 0, 2, 0, 0]);
    for (i, value) in [0.0f32, 1.0, 0.25, 0.75].into_iter().enumerate() {
        data[16 + i * 4..20 + i * 4].copy_from_slice(&value.to_le_bytes());
    }
    source.assignments.push(Record {
        kind: 1,
        target: "tjknobs-knob9".into(),
        data,
    });
    let list =
        |s: &Effect, side| payload_controls("Mod Delay", side, s, payload).unwrap_or_default();
    let items = list(&source, 'B');
    assert_eq!(items.keys().collect::<Vec<_>>(), [&"Delay A"]);
    assert!(list(&source, 'A').is_empty());
    let mut changed = source.clone();
    items["Delay A"].apply(&mut changed, 215.)?;
    assert!(readback(changed)?.assignments == source.assignments);
    for i in [0, 4, 23, 28] {
        let mut bad = source.clone();
        bad.assignments[0].data[i] ^= 1;
        assert!(list(&bad, 'B').is_empty());
    }
    source.assignments[0].target = "tjknobs-knob8".into();
    assert!(list(&source, 'B').is_empty());
    Ok(())
}

#[test]
fn looper_decay_and_filter_keep_integer_tokens_and_never_address_transport() -> Result<()> {
    let mut source = effect(5966337)?;
    let raw = serde_json::to_vec(&json!({
        "algorithm_name": "Looper", "product_id": "com.eventide.h9.looper",
        "version": "3", "tsyn": false, "mmix": 25., "mmix_start_exp": 0.25,
        "mmix_end_exp": 0.75, "sped": 50, "plmd": 0, "dcay": 12, "fltr": -10
    }))?;
    source.payload = Some(raw.clone());
    source.assignments.push(Record::from_mapping(&Mapping {
        knob: 10,
        control: "mmix".into(),
        kind: "expression".into(),
        source_code: Some(0),
        cc: None,
        hot_switch: None,
        start: Scalar::Float(0.25),
        end: Scalar::Float(0.75),
    })?);
    let items = payload_controls("Looper", 'A', &source, &raw).unwrap();
    assert_eq!(items.len(), 2);
    let mut changed = source.clone();
    for (label, value) in [("Loop Decay Rate", 44.), ("Filter", -2.)] {
        let item = &items[label];
        assert!(item.value(&ControlValue::Number(value + 0.1)).is_err());
        item.apply(&mut changed, item.value(&ControlValue::Number(value))?)?;
    }
    let next = readback(changed)?;
    assert!(next.assignments == source.assignments);
    let mut expected = Buffer::algorithm(&raw)?;
    expected.insert("dcay".into(), json!(44));
    expected.insert("fltr".into(), json!(-2));
    assert_eq!(
        Buffer::algorithm(next.payload.as_deref().unwrap())?,
        expected
    );
    assert!(payload_controls("Looper", 'B', &source, &raw).is_none());
    source.assignments[0].target = "tjknobs-knob6".into();
    assert!(payload_controls("Looper", 'A', &source, &raw).is_none());
    Ok(())
}

#[test]
fn independent_json_checks_all_scalar_types_and_every_controller_mirror() -> Result<()> {
    for (name, code) in [("Hall", 6160654), ("Looper", 5966337)] {
        let mut source = effect(code)?;
        let Profile::Json {
            product,
            version,
            expression,
            hot_switch_2,
            ..
        } = &PROFILES[name]
        else {
            unreachable!()
        };
        let mut v = json!({"algorithm_name":name,"product_id":product,"version":version,
            "preset_name":"Synthetic","tsyn":false,"slow_mode":false,"preset_mix":0.5,
            "bypa_normal":0.0,"bypt_normal":0,"tmpv":120,"mmix":25.0});
        if name == "Hall" {
            v["expression_pedal"] = json!(0);
            for key in [
                "in1_sens",
                "in2_sens",
                "killdry",
                "out1_sens",
                "out2_sens",
                "dcay",
                "ldcy",
                "hdcy",
                "hilv",
                "lolv",
                "mdlv",
                "mod_",
                "pdly",
                "size",
            ] {
                v[key] = json!(1.0);
            }
        } else {
            v["bypa"] = json!(false);
            v["expression_pedal"] = json!(0.0);
            v["rlen"] = json!(1.0);
            for key in [
                "dbmd", "dcay", "fltr", "plen", "plmd", "sped", "sres", "strt",
            ] {
                v[key] = json!(0);
            }
        }
        for (id, key) in expression {
            v[format!("{key}_start_exp")] = json!(0.75);
            v[format!("{key}_end_exp")] = json!(0.25);
            source.assignments.push(Record::from_mapping(&Mapping {
                knob: id.parse()?,
                control: key.clone(),
                kind: "expression".into(),
                source_code: Some(0),
                cc: None,
                hot_switch: None,
                start: Scalar::Float(0.75),
                end: Scalar::Float(0.25),
            })?);
        }
        for (id, key) in hot_switch_2 {
            v[format!("{key}_hot_switch")] = json!(1);
            source.assignments.push(Record::from_mapping(&Mapping {
                knob: id.parse()?,
                control: key.clone(),
                kind: "hot_switch".into(),
                source_code: None,
                cc: None,
                hot_switch: Some(2),
                start: Scalar::Integer(0),
                end: Scalar::Integer(1),
            })?);
        }
        let check = |effect: &Effect, side, data: &Value| -> Result<bool> {
            let mut target = effect.clone();
            target.payload = Some(serde_json::to_vec(data)?);
            Ok(portable_layout(
                name,
                side,
                &target,
                data.as_object().unwrap(),
            ))
        };
        assert!(check(&source, 'A', &v)?, "{name}");
        assert!(!check(&source, 'B', &v)?);
        for (key, val) in [
            ("mmix", json!(25)),
            ("tsyn", json!(true)),
            ("extra", json!(1.0)),
            ("tmpv", json!(120.0)),
            ("slow_mode", json!(true)),
            ("version", json!("unknown")),
        ] {
            let mut bad = v.clone();
            bad[key] = val;
            assert!(!check(&source, 'A', &bad)?);
        }
        let mut bad = v.clone();
        bad.as_object_mut().unwrap().remove("preset_mix");
        assert!(!check(&source, 'A', &bad)?);
        for i in 0..source.assignments.len() {
            let mut mismatch = source.clone();
            mismatch.assignments[i].data[28] ^= 1;
            assert!(!check(&mismatch, 'A', &v)?);
            mismatch.assignments.remove(i);
            assert!(!check(&mismatch, 'A', &v)?);
        }
    }
    Ok(())
}

#[test]
fn only_listed_decimal_controls_can_retain_whole_number_tokens() -> Result<()> {
    let mut delay = effect(5964801)?;
    let input = br#"{"algorithm_name":"Mod Delay","product_id":"com.eventide.h9.moddelay","version":"3","dlya":10,"dlyb":750,"mdpt":5.1}"#;
    delay.payload = Some(input.to_vec());
    let available = payload_controls("Mod Delay", 'B', &delay, input).unwrap();
    assert!(!available.contains_key("Delay A"));
    let field = &available["Delay B"];
    assert_eq!(field.describe()["domain"]["integer"], true);
    assert_eq!(field.describe()["domain"]["unit"], "ms");
    assert!(field.value(&ControlValue::Number(500.5)).is_err());
    field.apply(&mut delay, field.value(&ControlValue::Number(501.))?)?;
    let changed = readback(delay)?;
    let json = Buffer::algorithm(changed.payload.as_deref().unwrap())?;
    assert_eq!(json["dlyb"].as_i64(), Some(501));
    assert_eq!(json["dlya"].as_i64(), Some(10));
    assert_eq!(json["mdpt"], 5.1);
    Ok(())
}

#[test]
fn template_and_directory_unknowns_do_not_grant_editable_targets() -> Result<()> {
    let (lib, _) = super::super::tests::samples()?;
    let mut room = lib.examples["Room"][0].effect.clone();
    let available = |s: &Effect| inspect("Room", 'A', s, &lib.profile);
    assert!(available(&room).contains_key("High Frequency"));
    let mut other = room.assignments[0].clone();
    other.target = "tjknobs-knob4".into();
    room.assignments.push(other);
    let guarded = available(&room);
    assert!(!guarded.contains_key("High Frequency"));
    assert!(guarded.contains_key("Size"));
    room.assignments.last_mut().unwrap().target = "tjknobs-knob8".into();
    assert!(!available(&room).contains_key("Size"));
    room.assignments.last_mut().unwrap().target = "tjknobs-knob08".into();
    assert!(available(&room).is_empty());
    let rate = Range::Display(&DISPLAY["Bouquet Delay"].controls["LFO Rate"]);
    assert!(!rate.accepts(f64::from(0.01f32)));
    assert!(rate.accepts_encoded(0.01f32));
    assert!(!rate.accepts_encoded(0.01f32.next_down()));
    Ok(())
}

#[test]
fn spring_b_distinguishes_numbered_assignments_from_the_two_named_switches() -> Result<()> {
    let model = BOOK.named("Spring").unwrap();
    let mut side = effect(model.code)?;
    let assignment = |target: &str| Record {
        target: target.into(),
        kind: 1,
        data: [0; 32],
    };
    side.assignments.push(assignment("tjknobs-knob9"));
    let blocked = registered_targets(model, 'B', &side).unwrap();
    assert_eq!(blocked, BTreeSet::from(["dcay"]));
    side.assignments.push(assignment("tjknobs-knob7"));
    side.assignments.push(assignment("styp-obj"));
    side.assignments.push(assignment("trpp-obj"));
    let blocked = registered_targets(model, 'B', &side).unwrap();
    assert_eq!(blocked, BTreeSet::from(["dcay", "nspr", "styp", "trpp"]));
    side.assignments.push(assignment("nspr-obj"));
    assert!(registered_targets(model, 'B', &side).is_none());
    Ok(())
}

#[test]
fn object_menus_accept_the_exact_label_or_index_but_never_a_float_object() -> Result<()> {
    let name = "PolySynth";
    let key = "Wave1-obj";
    let groups = [ControlGroup {
        name: "Synth".into(),
        objects: vec![key.into()],
    }];
    let inspect = |effect: &Effect| objects(name, effect, &groups);
    let mut original = effect(0)?;
    original.objects = vec![Object {
        name: key.into(),
        properties: vec![(0, 3, 0)],
    }];
    let controls = inspect(&original);
    let entry = &controls["Wave 1"];
    assert_eq!(entry.describe()["encoding"], "object_integer");
    assert_eq!(entry.describe()["domain"]["choices"][2], "Wide Pulse");
    for value in [
        ControlValue::Number(2.),
        ControlValue::Label("Wide Pulse".into()),
    ] {
        let mut changed = original.clone();
        let n = entry.value(&value)?;
        entry.apply(&mut changed, n)?;
        assert_eq!(changed.objects[0].properties, [(0, 3, 2)]);
        let mut observed = readback(changed.clone())?;
        let options = inspect(&observed);
        let check = &options["Wave 1"];
        check.apply(&mut observed, n)?;
        assert!(observed == changed);
        check.apply(&mut observed, 0.)?;
        assert!(observed == original);
    }
    for invalid in [
        ControlValue::Number(1.00000001),
        ControlValue::Number(-1.),
        ControlValue::Number(5.),
        ControlValue::Label("Wide pulse".into()),
        ControlValue::Label("2".into()),
    ] {
        assert!(entry.value(&invalid).is_err());
    }
    for fault in ["code", "kind", "position", "ordinal", "target", "duplicate"] {
        let mut bad = original.clone();
        match fault {
            "code" => bad.code = 9999,
            "kind" => bad.objects[0].properties[0].1 = 1,
            "position" => bad.objects[0].properties.push((1, 1, 0)),
            "ordinal" => bad.objects[0].properties[0].2 = 5,
            "target" => bad.assignments.push(Record {
                target: key.into(),
                kind: 1,
                data: [0; 32],
            }),
            _ => bad.objects.push(bad.objects[0].clone()),
        }
        assert!(inspect(&bad).is_empty(), "{fault}");
    }
    assert!(objects(name, &original, &[]).is_empty());
    Ok(())
}

#[test]
fn vocal_quant_error_requires_the_unassigned_enabled_selector() -> Result<()> {
    let names = ["Quant-obj", "quant_thresh-obj"];
    let groups = [ControlGroup {
        name: "Test".into(),
        objects: names.map(String::from).into(),
    }];
    let inspect = |s: &Effect| objects("VocalShift", s, &groups);
    let mut original = effect(0)?;
    original.objects = vec![
        Object {
            name: names[0].into(),
            properties: vec![(0, 3, 1)],
        },
        row(names[1], 3.),
    ];
    let fields = inspect(&original);
    let amount = &fields["Quant Error"];
    assert_eq!(amount.describe()["domain"]["unit"], "cents");
    assert_eq!(
        amount.describe()["domain"]["requires"],
        json!({"control":"Quant","any_of":["on"]})
    );
    assert_eq!(amount.describe()["domain"]["integer"], true);
    for value in [-1., 1.0000000001, 50.5] {
        assert!(amount.value(&ControlValue::Number(value)).is_err());
    }
    let mut edited = original.clone();
    amount.apply(&mut edited, amount.value(&ControlValue::Number(50.))?)?;
    let mut observed = readback(edited.clone())?;
    assert!(edited == observed);
    inspect(&observed)["Quant Error"].apply(&mut observed, amount.original)?;
    assert!(original == observed);
    for fault in 0..9 {
        let mut bad = original.clone();
        match fault {
            0 => bad.objects[0].properties[0].2 = 0,
            1 => bad.objects[0].properties[0].1 = 1,
            2 => bad.objects[1].properties.push((1, 1, 0)),
            3 => bad.objects[1].properties.push((2, 3, 0)),
            4 => bad.objects[1].properties[0].2 = 1.5f32.to_bits(),
            5 => bad.properties.get_mut(&4).unwrap().scalar = PropertyValue::Integer(1),
            6 => bad.objects.push(bad.objects[0].clone()),
            n => bad.assignments.push(Record {
                target: names[n - 7].into(),
                kind: 1,
                data: [0; 32],
            }),
        }
        assert!(!inspect(&bad).contains_key("Quant Error"), "fault {fault}");
    }
    Ok(())
}

#[test]
fn synced_single_value_controls_do_not_authorize_their_linked_variants() -> Result<()> {
    for (name, code, key, label, first, next) in [
        ("Glitch", 0, "INTERRUPT-obj", "Interrupt", 0., 1.),
        (
            "Cosmic Web",
            6513409,
            "AutoRetrig-obj",
            "AutoRetrig",
            -21.,
            -50.,
        ),
    ] {
        let groups = [ControlGroup {
            name: "Test".into(),
            objects: vec![key.into()],
        }];
        let inspect = |s: &Effect| objects(name, s, &groups);
        let mut original = effect(code)?;
        original.properties.get_mut(&4).unwrap().scalar = PropertyValue::Integer(1);
        original.objects = vec![if name == "Glitch" {
            Object {
                name: key.into(),
                properties: vec![(0, 3, first as u32)],
            }
        } else {
            row(key, first)
        }];
        let controls = inspect(&original);
        let c = &controls[label];
        assert!(c.tempo_sync);
        assert!(c.value(&ControlValue::Number(0.5)).is_err());
        let mut edited = original.clone();
        c.apply(&mut edited, c.value(&ControlValue::Number(next))?)?;
        let mut read = readback(edited.clone())?;
        assert!(read == edited);
        inspect(&read)[label].apply(&mut read, c.original)?;
        assert!(read == original);
        for extra in [(2, 3, 0), (1, 1, 0)] {
            let mut linked = original.clone();
            linked.objects[0].properties.push(extra);
            assert!(!inspect(&linked).contains_key(label));
        }
        original.assignments.push(Record {
            target: key.into(),
            kind: 1,
            data: [0; 32],
        });
        assert!(!inspect(&original).contains_key(label));
    }
    Ok(())
}

#[test]
fn assigned_and_linked_objects_cannot_be_edited_by_position() -> Result<()> {
    let name = "PolySynth";
    let mut side = effect(0)?;
    side.objects = vec![
        row("Cutoff-obj", 31.5),
        row("Attack-obj", 240.),
        row("Spread-obj", 0.5),
    ];
    side.objects[1].properties.insert(0, (2, 3, 0));
    side.assignments.push(Record {
        target: "Cutoff-obj".into(),
        kind: 0,
        data: [0; 32],
    });
    let groups = [ControlGroup {
        name: "Synth".into(),
        objects: vec!["Attack-obj".into(), "Cutoff-obj".into()],
    }];
    let inspect = |s: &Effect| objects(name, s, &groups);
    let matches = inspect(&side);
    assert_eq!(matches.len(), 1);
    let attack = &matches["Attack"];
    let mut edited = side.clone();
    attack.apply(&mut edited, 45.)?;
    let mut expected = side.clone();
    expected.objects[1].properties[1].2 = 45.0f32.to_bits();
    assert!(readback(edited)? == expected);
    for properties in [
        vec![(0, 3, 240)],
        vec![(0, 1, f32::NAN.to_bits())],
        vec![(0, 1, 1f32.to_bits())],
        vec![(0, 1, 9f32.to_bits()), (1, 1, 0)],
        vec![(0, 1, 9f32.to_bits()), (2, 3, 1)],
    ] {
        let mut invalid = side.clone();
        invalid.objects[1].properties = properties;
        assert!(inspect(&invalid).is_empty());
    }
    side.objects.push(side.objects[1].clone());
    assert!(inspect(&side).is_empty());
    Ok(())
}

#[test]
fn tempo_mode_restricts_objects_to_reviewed_single_properties() -> Result<()> {
    let name = "GrainMod";
    let mut side = effect(0)?;
    side.properties.get_mut(&4).unwrap().scalar = PropertyValue::Integer(1);
    let menu = Object {
        name: "TRIG_MOD_SHAPE-obj".into(),
        properties: vec![(0, 3, 1)],
    };
    side.objects = vec![
        row("MIX-obj", 54.25),
        row("DELAY_ms-obj", 300.),
        row("TRIGGER_RATE-obj", 2.),
        row("REVERB-obj", 5.5),
        menu,
    ];
    let groups = [ControlGroup {
        name: "Synthetic".into(),
        objects: side.objects.iter().map(|r| r.name.clone()).collect(),
    }];
    let inspect = |s: &Effect| objects(name, s, &groups);
    let controls = inspect(&side);
    assert_eq!(
        controls.keys().copied().collect::<Vec<_>>(),
        ["Mix", "Reverb", "Trig Shape"]
    );
    assert_eq!(controls["Mix"].describe()["tempo_sync"], true);
    let mut changed = side.clone();
    controls["Mix"].apply(&mut changed, 46.)?;
    controls["Trig Shape"].apply(&mut changed, 2.)?;
    let mut observed = readback(changed.clone())?;
    assert!(changed == observed);
    let reversed = inspect(&observed);
    for label in ["Mix", "Trig Shape"] {
        reversed[label].apply(&mut observed, controls[label].original)?;
    }
    assert!(observed == side);
    for extra in [(1, 1, 0), (2, 3, 0), (2, 3, 1)] {
        let mut linked = side.clone();
        linked.objects[0].properties.push(extra);
        assert!(!inspect(&linked).contains_key("Mix"));
    }
    side.properties.get_mut(&4).unwrap().scalar = PropertyValue::Integer(2);
    assert!(inspect(&side).is_empty());
    Ok(())
}

#[test]
fn hall_mix_changes_one_literal_token_and_rejects_companion_fields() -> Result<()> {
    let mut side = effect(6160654)?;
    let input = br#"{"algorithm_name":"Hall","product_id":"com.eventide.h9.hall","version":"3","tsyn":false,"mmix":21.750000,"mod_":32.000,"preset_mix":0.18750}"#;
    side.payload = Some(input.to_vec());
    let inspect = |s: &Effect| {
        payload_controls("Hall", 'A', s, s.payload.as_deref().unwrap()).unwrap_or_default()
    };
    let mix = &inspect(&side)["Mix"];
    assert_eq!(mix.key, "mmix");
    let mut changed = side.clone();
    mix.apply(&mut changed, mix.value(&ControlValue::Number(23.))?)?;
    assert!(readback(changed.clone())? == changed);
    assert_eq!(
        std::str::from_utf8(changed.payload.as_deref().unwrap())?,
        std::str::from_utf8(input)?.replace("21.750000", "23.0")
    );
    for key in [
        "mmix_start_exp",
        "mmix_hot_switch",
        "mmix_denormalized_pretaper",
        "mmix_other",
    ] {
        let mut bad = side.clone();
        let mut fields = Buffer::algorithm(input)?;
        fields.insert(key.into(), json!(0.25));
        bad.payload = Some(serde_json::to_vec(&fields)?);
        assert!(!inspect(&bad).contains_key("Mix"));
        assert!(inspect(&bad).contains_key("Mod Level"));
    }
    Ok(())
}

#[test]
fn auto_selection_considers_controls_once_and_never_switches_a_pinned_sound() -> Result<()> {
    let (mut lib, _) = super::super::tests::samples()?;
    let e = &lib.examples["Room"][0];
    let mut first = Example {
        effect: e.effect.clone(),
        reference: e.reference.clone(),
    };
    first.reference.program = 1;
    first.effect.properties.get_mut(&4).unwrap().scalar = PropertyValue::Integer(1);
    lib.examples.get_mut("Room").unwrap().insert(0, first);
    let report = lib.summary(Some("Room"));
    let choices = &report["effects"]["Room"]["choices"];
    assert_eq!(choices[0]["editable_controls"], json!({}));
    let editable = &choices[1]["editable_controls"];
    assert_eq!(editable["Mix"]["domain"]["unit"], "%");
    assert_eq!(editable["Mix"]["working_write"], false);
    assert!(editable.get("Decay").is_none());
    let mut doc =
        json!({"format":draft::FORMAT,"version":1,"name":"Turn","a":{"algorithm":"Room"}});
    let pinned = lib.compile(&serde_json::to_vec(&doc)?, None)?;
    assert_eq!(pinned.report["definition"]["a"]["reference"]["program"], 1);
    let edits = Adjustment::parse_list(br#"[{"at":"A","control":"Mix","value":20}]"#)?;
    assert!(
        lib.compile(
            pinned.report["yaml"].as_str().unwrap().as_bytes(),
            Some(&edits)
        )
        .is_err()
    );
    doc["a"]["controls"] = json!({"Mix":20});
    let chosen = lib.compile(&serde_json::to_vec(&doc)?, None)?;
    assert_eq!(chosen.report["definition"]["a"]["reference"]["program"], 3);
    doc["a"]["reference"] = json!(1);
    assert!(lib.compile(&serde_json::to_vec(&doc)?, None).is_err());
    let checks = regression(&lib)?;
    assert_eq!(checks["algorithms"], 3);
    assert_eq!(checks["controls"], checks["unchanged_repeats"]);
    assert_eq!(checks["device_writes"], 0);
    Ok(())
}

#[test]
fn saved_pairs_require_both_known_typed_properties_and_no_assignment() -> Result<()> {
    for (name, key) in [
        ("PolyFlex", "Mix:1-obj"),
        ("Polyphony", "AutoEQAmount-obj"),
        ("Prism Shift", "AutoEQAmount:1-obj"),
        ("Instant Flanger", "hipc-obj"),
    ] {
        let Profile::Objects {
            independent, codes, ..
        } = &PROFILES[name]
        else {
            unreachable!()
        };
        let [first, last] = Effect::save_points(name, key).unwrap();
        let mut original = effect(codes[0])?;
        let obj = |pair: (f32, f32)| Object {
            name: key.to_owned(),
            properties: vec![(0, 1, pair.0.to_bits()), (1, 1, pair.1.to_bits())],
        };
        original.objects.push(obj(first));
        let inspect =
            |e: &Effect| reviewed_object(name, independent[key], key, e, &BTreeSet::from([key]));
        let (_, control) = inspect(&original).unwrap();
        assert!(
            control
                .value(&ControlValue::Number(f64::from(first.0) + 0.5))
                .is_err()
        );
        let mut next = original.clone();
        control.apply(&mut next, last.0)?;
        assert!(next.objects[0] == obj(last));
        let mut restored = readback(next)?;
        inspect(&restored)
            .unwrap()
            .1
            .apply(&mut restored, first.0)?;
        assert!(original == restored);
        for fault in 0..5 {
            let mut other = original.clone();
            match fault {
                0 => other.objects[0].properties[1].2 += 1,
                1 => other.objects[0].properties[0].2 += 1,
                2 => other.objects[0].properties.push((2, 3, 0)),
                3 => other.objects.push(obj(first)),
                _ => other.assignments.push(Record {
                    kind: 1,
                    data: [0; 32],
                    target: key.into(),
                }),
            }
            assert!(inspect(&other).is_none());
        }
    }
    Ok(())
}

#[test]
fn trigger_requires_two_unassigned_amounts_and_excludes_manual() -> Result<()> {
    let mut original = effect(0)?;
    original.objects = vec![
        row("CHANCE-obj", 19.),
        row("ENVSENS-obj", 23.),
        Object {
            name: "TRIGMODE-obj".into(),
            properties: vec![(0, 3, 1)],
        },
    ];
    let dir = BTreeSet::from(["CHANCE-obj", "ENVSENS-obj", "TRIGMODE-obj"]);
    let t = trigger_mode(&original, &dir).unwrap();
    assert!(t.value(&ControlValue::Label("Manual".into())).is_err());
    assert!(t.value(&ControlValue::Number(2.)).is_err());
    let mut next = original.clone();
    t.apply(&mut next, t.value(&ControlValue::Label("Chance".into()))?)?;
    let mut back = readback(next)?;
    trigger_mode(&back, &dir).unwrap().apply(&mut back, 1.)?;
    assert!(original == back);
    for key in dir.iter().copied() {
        let mut bad = original.clone();
        bad.assignments.push(Record {
            kind: 1,
            data: [0; 32],
            target: key.into(),
        });
        assert!(trigger_mode(&bad, &dir).is_none());
    }
    Ok(())
}
