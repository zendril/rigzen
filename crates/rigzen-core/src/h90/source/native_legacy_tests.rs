use super::super::tests::{effect, readback};
use super::*;

fn example(name: &str, profile: &'static Layout) -> Result<Effect> {
    let book: Value =
        serde_json::from_str(include_str!("../comparison/native_controls/profiles.json"))?;
    let layout = &book["effects"][name];
    assert_eq!(layout["code"], profile.code, "{name}");
    let mut source = effect(profile.code)?;
    source.properties.get_mut(&4).unwrap().scalar =
        PropertyValue::Integer(u32::from(profile.tempo_mode));
    let mut payload = json!({"algorithm_name":name,"preset_name":"Synthetic","product_id":layout["product"],
        "version":layout["version"],"slow_mode":false,"tsyn":profile.payload_sync});
    let knobs = layout["controls"].as_array().unwrap();
    for row in knobs {
        if name == "TriceraChorus" && row["object"] == "envm-obj" {
            payload["enve"] = json!(53.0);
            payload["enve_denormalized_pretaper"] = json!(2.75);
            continue;
        }
        let key = row["saved"].as_str().unwrap();
        payload[key] = if row["kind"] == "integer" {
            json!(1)
        } else {
            json!(0.5)
        };
    }
    if let Some(refs) = &profile.switch_references {
        for (key, target) in SWITCH_KEYS.into_iter().zip(refs) {
            payload[key] = json!(target);
        }
    }
    for (key, value) in &profile.selectors {
        payload[key] = json!(f64::from(*value));
    }
    for key in &profile.preserved_expression {
        payload[format!("{key}_start_exp")] = json!(0.125);
        payload[format!("{key}_end_exp")] = json!(0.625);
    }
    for key in &profile.preserved_switch {
        payload[format!("{key}_hot_switch")] = json!(0.375);
    }
    for (_, key, domain) in profile.candidates(name).unwrap() {
        // Use the exact native precision written by a prior scalar edit.
        payload[key] = json!(f64::from(domain.endpoints()[0] as f32));
    }
    source.payload = Some(serde_json::to_vec(&payload)?);
    for (key, ids) in &profile.controllers {
        let general = matches!(key.as_str(), HOT | INPUT | OUTPUT);
        let target = if general {
            key
        } else {
            knobs.iter().find(|row| row["saved"] == *key).unwrap()["object"]
                .as_str()
                .unwrap()
        };
        for &id in ids {
            let mut data = [0; 32];
            data[..16].copy_from_slice(&[
                0,
                0,
                3,
                0,
                id,
                0,
                0,
                0,
                255,
                255,
                255,
                255,
                0,
                if id < 3 { 2 } else { 5 },
                0,
                0,
            ]);
            let endpoint = if key == OUTPUT { -3.5 } else { 0.25 };
            for (i, v) in [0.0f32, 1., 0.75, endpoint].into_iter().enumerate() {
                data[16 + 4 * i..20 + 4 * i].copy_from_slice(&v.to_le_bytes());
            }
            source.assignments.push(Record {
                target: target.into(),
                kind: u32::from(!general),
                data,
            });
        }
    }
    source.assignments.reverse();
    Ok(source)
}

#[test]
fn independent_switch_references_require_all_three_registered_targets() -> Result<()> {
    for (name, layout) in LAYOUTS.iter() {
        let Some(keys) = &layout.switch_references else {
            continue;
        };
        let effect = if layout.test_only.is_empty() {
            example(name, layout)?
        } else {
            Effect::synthetic_taper(name)?
        };
        let payload = Buffer::algorithm(effect.payload.as_deref().unwrap())?;
        let matches = |fields: &Payload| portable_layout(name, layout.side, &effect, fields);
        assert!(matches(&payload), "{name}");
        for (i, key) in SWITCH_KEYS.iter().enumerate() {
            let mut changed = payload.clone();
            changed.remove(*key);
            assert!(!matches(&changed));
            for invalid in [
                json!("unknown"),
                json!(keys[(i + 1) % 3]),
                json!(7),
                Value::Null,
            ] {
                changed.insert(key.to_string(), invalid);
                assert!(!matches(&changed));
            }
            let mut missing = payload.clone();
            missing.remove(&keys[i]);
            assert!(!matches(&missing));
        }
    }
    Ok(())
}

#[test]
fn portable_legacy_profiles_rebuild_every_controller_and_link_without_a_library() -> Result<()> {
    use crate::h90::source::tone::native::tests::samples;
    let (library, _) = samples()?;
    let mut draft = library.compile(
        br#"{"format":"rigzen.h90.draft","version":1,
        "name":"Synthetic","a":{"algorithm":"Room","reference":3}}"#,
        None,
    )?;
    let original = draft.program.clone();
    let names = draft.names.clone();
    drop(library);
    for (name, layout) in LAYOUTS.iter() {
        draft.program = original.clone();
        draft.names.clone_from(&names);
        let i = usize::from(layout.side == 'B');
        draft.program.effects[i] = example(name, layout)?;
        draft.names[i] = name.clone();
        if !layout.test_only.is_empty() {
            assert!(draft.portable().is_err(), "{name}");
            draft.program.effects[i] = Effect::synthetic_taper(name)?;
        }
        let resolved = draft
            .resolved_program()
            .with_context(|| format!("resolving {name}"))?;
        let yaml = resolved["yaml"].as_str().unwrap();
        let sound = crate::sound::SoundDefinition::parse("synthetic", yaml.as_bytes())?;
        let bytes = sound.rebuild()?.files.remove("h90-offline.pgm90").unwrap();
        assert!(NativeProgram::decode(&bytes)? == draft.program, "{name}");
    }
    Ok(())
}

#[test]
fn independent_legacy_knobs_use_native_labels_and_round_trip_into_working_changes() -> Result<()> {
    use crate::h90::source::tone::native::tests::samples;
    use crate::sound::session::{Format, Key, Library, Session, Stored};
    struct File(Vec<u8>);
    impl Library for File {
        fn read(&self, _: &Key) -> Result<Option<Stored>> {
            Ok(Some(Stored {
                format: Format::Yaml,
                bytes: self.0.clone(),
            }))
        }
        fn publish(&self, _: &Key, _: Option<&Stored>, _: &Stored) -> Result<()> {
            panic!("a revision must not publish a program")
        }
    }
    let (library, _) = samples()?;
    let mut draft = library.compile(
        br#"{"format":"rigzen.h90.draft","version":1,
        "name":"Synthetic","a":{"algorithm":"Room","reference":3}}"#,
        None,
    )?;
    let edit = |control: &str, value: Value| Adjustment {
        at: "A".into(),
        control: control.into(),
        value,
        scene: None,
    };
    for (name, label, key, input, expected) in [
        ("Band Delay", "Wet Mix", "mmix", json!(27), 27.),
        ("Band Delay", "Mod Depth", "mdpt", json!(4), 4.),
        ("Diatonic", "Mix", "mmix", json!(22), 22.),
        ("Diatonic", "Quant", "Quant", json!("On"), 1.),
        ("Mod Delay", "Filter", "fltr", json!(-17), -17.),
    ] {
        draft.program.effects[0] = example(name, &LAYOUTS[name])?;
        draft.names[0] = name.into();
        let original = draft.portable()?;
        let resolved = draft.resolved_program()?;
        let yaml = resolved["yaml"].as_str().unwrap();
        let mut session = Session::new(File(yaml.as_bytes().to_vec()), 60, false, false)?;
        let opened = session.open("example")?;
        assert_eq!(opened["editable_controls"], resolved["editable_controls"]);
        let info = &opened["editable_controls"]["A"][label];
        assert_eq!(info["key"], key, "{name}.{label}");
        assert_eq!(info["working_write"], false);
        let change = edit(label, input);
        session.adjust(std::slice::from_ref(&change))?;
        let next = original.revised(std::slice::from_ref(&change))?;
        let mut expected_program = draft.program.clone();
        let raw = expected_program.effects[0].payload.as_mut().unwrap();
        replace_number(raw, key, json!(expected))?;
        let built = next.build()?;
        assert!(
            NativeProgram::decode(&built.files["h90-offline.pgm90"])? == expected_program,
            "{name}.{label}"
        );
        let recovered = original.working_changes(&next)?;
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0].at, "A");
        assert_eq!(recovered[0].control, label);
        assert_eq!(recovered[0].value, expected);
        let repeat = next.revised(std::slice::from_ref(&change))?;
        assert!(next.working_changes(&repeat)?.is_empty());
        assert!(original.revised(&[change.clone(), change.clone()]).is_err());
        assert!(original.revised(&[edit(label, json!(99999))]).is_err());
        if name == "Band Delay" {
            assert!(original.revised(&[edit(label, json!(2.25))]).is_err());
            assert!(original.revised(&[edit("Feedback A", json!(30))]).is_err());
            assert!(
                original
                    .revised(&[edit("mmix_start_exp", json!(0.25))])
                    .is_err()
            );
            // A separately valid file can still contain hidden drift. The
            // working projection must account for every byte of the sound.
            draft.program = expected_program;
            replace_number(
                draft.program.effects[0].payload.as_mut().unwrap(),
                "mmix_start_exp",
                json!(0.25),
            )?;
            assert!(original.working_changes(&draft.portable()?).is_err());
        }
    }
    Ok(())
}

#[test]
fn position_fields_require_the_whole_controller_layout_and_no_saved_mirrors() -> Result<()> {
    let name = "MicroPitch";
    let original = example(name, &LAYOUTS[name])?;
    let fields = |e: &Effect| {
        let payload = Buffer::algorithm(e.payload.as_deref().unwrap()).unwrap();
        e.position_fields(name, 'B', &payload).unwrap_or_default()
    };
    assert_eq!(fields(&original)["pmix"], "tjknobs-knob9");
    assert!(!fields(&original).contains_key("dlyb"));
    for (key, value) in [
        ("pmix_start_exp", json!(0.25)),
        ("pmix_end_exp", json!(0.5)),
        ("pmix_hot_switch", json!(0.75)),
        ("pmix_denormalized_pretaper", json!(3.)),
        ("pmix_other", json!(1.)),
        ("pmix", json!(1)),
        ("tjknobs-knob9", json!(0.5)),
        ("tsyn", json!(true)),
        ("version", json!("unknown")),
    ] {
        let mut altered = original.clone();
        let mut payload = Buffer::algorithm(altered.payload.as_deref().unwrap())?;
        payload.insert(key.into(), value);
        altered.payload = Some(serde_json::to_vec(&payload)?);
        assert!(!fields(&altered).contains_key("pmix"), "{key}");
    }
    let mut mapped = original.clone();
    mapped.assignments[0].target = "tjknobs-knob9".into();
    assert!(fields(&mapped).is_empty());
    mapped = original.clone();
    mapped.assignments.clear();
    assert!(fields(&mapped).is_empty());
    // This endpoint remains in the payload without an assignment record.
    let sculpt = example("Sculpt", &LAYOUTS["Sculpt"])?;
    let native = Buffer::algorithm(sculpt.payload.as_deref().unwrap())?;
    let available = sculpt.position_fields("Sculpt", 'A', &native).unwrap();
    assert!(available.contains_key("bdmx") && !available.contains_key("penv"));
    let ring = example("RingMod", &LAYOUTS["RingMod"])?;
    let native = Buffer::algorithm(ring.payload.as_deref().unwrap())?;
    assert!(
        !ring
            .position_fields("RingMod", 'A', &native)
            .unwrap()
            .contains_key("type")
    );
    let synced = example("Digital Delay", &LAYOUTS["Digital Delay"])?;
    let native = Buffer::algorithm(synced.payload.as_deref().unwrap())?;
    assert!(
        synced
            .position_fields("Digital Delay", 'A', &native)
            .is_none()
    );
    Ok(())
}

#[test]
fn synchronized_payload_exposes_only_pinned_grid_keys_with_tempo_mode_off() -> Result<()> {
    for (name, side, expected) in [
        ("Diatonic", 'A', &["key_", "scal"][..]),
        (
            "HarPeggiator",
            'B',
            &["arpa", "arpb", "efxa", "efxb", "rtma", "rtmb"][..],
        ),
    ] {
        let original = example(name, &LAYOUTS[name])?;
        let fields = |effect: &Effect| {
            let data = Buffer::algorithm(effect.payload.as_deref().unwrap()).unwrap();
            effect
                .position_fields(name, side, &data)
                .unwrap_or_default()
        };
        let eligible = fields(&original);
        assert_eq!(eligible.keys().copied().collect::<Vec<_>>(), expected);
        let key = expected[0];
        let mut mapped = original.clone();
        mapped.assignments[0].target = eligible[key].into();
        assert!(fields(&mapped).is_empty());
        let mut tempo = original.clone();
        tempo.properties.get_mut(&4).unwrap().scalar = PropertyValue::Integer(1);
        assert!(fields(&tempo).is_empty());
        for (field, value) in [
            ("tsyn".to_owned(), json!(false)),
            ("slow_mode".to_owned(), json!(true)),
            (eligible[key].to_owned(), json!(0.25)),
            (format!("{}_extra", key.trim_end_matches('_')), json!(0.25)),
            (key.to_owned(), json!(1)),
        ] {
            let mut altered = original.clone();
            let mut data = Buffer::algorithm(original.payload.as_deref().unwrap())?;
            data.insert(field.clone(), value);
            altered.payload = Some(serde_json::to_vec(&data)?);
            assert!(!fields(&altered).contains_key(key), "{name} {field}");
        }
    }
    Ok(())
}

#[test]
fn every_legacy_field_round_trips_without_changing_any_controller_record() -> Result<()> {
    let _: Value = crate::source::change_document(include_bytes!("native_legacy.json"))?;
    for (name, p) in LAYOUTS.iter() {
        if !p.test_only.is_empty() {
            continue;
        }
        if let Some(model) = BOOK.named(name) {
            assert_eq!(name, "Rotary");
            assert_ne!(model.code, p.code);
        }
        if let Some(Profile::Json { fields, codes, .. }) = PROFILES.get(name)
            && codes.contains(&p.code)
        {
            assert!(fields.iter().all(|(label, key)| {
                p.fields.get(label) == Some(key)
                    || p.preserved_expression.contains(key)
                    || p.independent
                        .get(key)
                        .is_some_and(|&i| numeric_domain(name, i).is_some_and(|d| d.2 == label))
            }));
        }
        let mut start = example(name, p)?;
        let fields =
            payload_controls(name, p.side, &start, start.payload.as_ref().unwrap()).unwrap();
        assert_eq!(
            fields.len(),
            p.fields.len() + p.independent.len() + p.measured.len() + p.menus.len()
                - usize::from(name == "MicroPitch"),
            "{name}"
        );
        let original = start.clone();
        for (label, c) in &fields {
            if let Some(key) = p.fields.get(*label) {
                assert_eq!(c.key, key);
            } else if let Some((index, expected)) = p.menus.get(c.key) {
                assert_eq!(*label, expected);
                let (object, integer) = legacy_field(name, *index, c.key).unwrap();
                assert!(integer);
                let labels = menu(name, *index, object, label).unwrap();
                let report = c.describe();
                assert_eq!(report["encoding"], "json_float");
                assert_eq!(
                    report["domain"]["choices"],
                    json!(labels.split(',').collect::<Vec<_>>())
                );
                for (i, text) in labels.split(',').enumerate() {
                    assert_eq!(c.value(&ControlValue::Label(text.into()))?, i as f32);
                }
                for n in [-1., 0.5, 1.000000001, c.range.endpoints()[1] + 1.] {
                    assert!(c.value(&ControlValue::Number(n)).is_err());
                }
                assert!(c.value(&ControlValue::Label("unexpected".into())).is_err());
            } else if let Some(&index) = p.measured.get(c.key) {
                let (expected, range) = measured(name, index, c.key).unwrap();
                assert_eq!(expected, *label);
                let tested = range.endpoints()[1];
                for other in [tested + 0.01, tested - 0.01] {
                    assert!(c.value(&ControlValue::Number(other)).is_err());
                }
            } else {
                let index = p.independent[c.key];
                assert_eq!(numeric_domain(name, index).unwrap().2, *label);
                assert_eq!(c.describe()["tempo_sync"], p.tempo_mode);
                assert!(
                    c.value(&ControlValue::Number(c.range.endpoints()[1] + 1.))
                        .is_err()
                );
            }
            let [_, high] = c.range.endpoints();
            let value = c.value(&ControlValue::Number(high))?;
            c.apply(&mut start, value)?;
            assert_eq!(c.describe()["working_write"], false);
        }
        assert!(
            original != start && readback(start.clone())? == start,
            "{name}"
        );
        assert!(original.assignments == start.assignments);
        let next = payload_controls(name, p.side, &start, start.payload.as_ref().unwrap()).unwrap();
        assert_eq!(next.len(), fields.len(), "{name}");
        for (label, c) in &next {
            c.apply(&mut start, fields[label].original)?;
        }
        assert!(original == start, "{name}");
    }
    Ok(())
}

#[test]
fn legacy_choices_preserve_decimal_tokens_and_reject_aliases_and_assignments() -> Result<()> {
    for (name, key, label) in [
        ("Diatonic", "Quant", "Quant"),
        ("Quadravox", "Quant", "Quant"),
        ("Sculpt", "stereo_mode", "Stereo Mode"),
        ("MicroPitch", "shape", "Shape"),
    ] {
        let profile = &LAYOUTS[name];
        let start = example(name, profile)?;
        let inspect = |e: &Effect| {
            payload_controls(name, profile.side, e, e.payload.as_ref().unwrap()).unwrap_or_default()
        };
        let fields = inspect(&start);
        let control = &fields[label];
        let high = control.range.endpoints()[1];
        let mut edited = start.clone();
        control.apply(&mut edited, high as f32)?;
        let raw = edited.payload.as_ref().unwrap();
        assert_eq!(Buffer::algorithm(raw)?[key], json!(high));
        assert!(edited.assignments == start.assignments);
        let object = legacy_field(name, profile.menus[key].0, key).unwrap().0;
        for fault in 0..8 {
            let mut bad = start.clone();
            let raw = bad.payload.as_mut().unwrap();
            let mut values = Buffer::algorithm(raw)?;
            match fault {
                0 => values[key] = json!(1),
                1 => values[key] = json!(0.5),
                2 => values[key] = json!(high + 1.0),
                3 => values[key] = json!(1.000000001),
                4 => {
                    values.remove(key);
                }
                5 => {
                    values.insert(object.into(), json!(1.0));
                }
                6 => {
                    values.insert(format!("{key}_hot_switch"), json!(1.0));
                }
                _ => bad.assignments[0].target = object.into(),
            }
            *raw = serde_json::to_vec(&values)?;
            assert!(!inspect(&bad).contains_key(label), "{name}, fault {fault}");
        }
    }
    // An explicit decimal zero survives native readback as Off, an
    // absent or differently typed field remains unsupported.
    let mut other = example("Quadravox", &LAYOUTS["Quadravox"])?;
    replace_number(other.payload.as_mut().unwrap(), "Quant", json!(0.0))?;
    let observed = readback(other.clone())?;
    assert!(observed == other);
    assert_eq!(
        payload_controls(
            "Quadravox",
            'A',
            &observed,
            observed.payload.as_ref().unwrap()
        )
        .unwrap()["Quant"]
            .original,
        0.
    );
    Ok(())
}

#[test]
fn alternate_rotary_and_envelope_layouts_keep_unverified_fields_locked() -> Result<()> {
    let name = "Rotary";
    let mut rotary = example(name, &LAYOUTS[name])?;
    let available = |e: &Effect| payload_controls(name, 'A', e, e.payload.as_deref().unwrap());
    let items = available(&rotary).unwrap();
    assert!(
        items
            .values()
            .all(|c| matches!(c.key, "mmis" | "tone" | "dmod" | "smod" | "mrat"))
    );
    replace_number(rotary.payload.as_mut().unwrap(), "msrc", json!(0.0))?;
    assert!(available(&rotary).is_none());
    let name = "TriceraChorus";
    let mut tri = example(name, &LAYOUTS[name])?;
    let available = |e: &Effect| payload_controls(name, 'A', e, e.payload.as_deref().unwrap());
    let fields = available(&tri).unwrap();
    assert_eq!(fields.len(), 1);
    assert_eq!(fields["Env Rate"].key, "envr");
    let mut extra = Buffer::algorithm(tri.payload.as_deref().unwrap())?;
    extra.insert("envmix".into(), json!(0.));
    tri.payload = Some(serde_json::to_vec(&extra)?);
    assert!(available(&tri).is_none());
    extra.remove("envmix");
    extra.remove("enve_denormalized_pretaper");
    tri.payload = Some(serde_json::to_vec(&extra)?);
    assert!(available(&tri).is_none());
    Ok(())
}

#[test]
fn gain_and_embedded_endpoints_are_preserved_and_never_edited() -> Result<()> {
    let name = "CrushStation";
    let source = example(name, &LAYOUTS[name])?;
    let fields = |e: &Effect| payload_controls(name, 'B', e, e.payload.as_ref().unwrap());
    let permitted = fields(&source).unwrap();
    assert_eq!(permitted.len(), 7);
    assert_eq!(permitted["Gate Thresh"].key, "gthr");
    for key in ["mmix", "ssag", "cntr", OUTPUT] {
        assert!(permitted.values().all(|c| c.key != key));
    }
    for fault in 0..8 {
        let mut bad = source.clone();
        let gain = bad
            .assignments
            .iter_mut()
            .find(|r| r.target == OUTPUT)
            .unwrap();
        match fault {
            0 => gain.target = "alg-in-gain-obj".into(),
            1 => gain.kind = 1,
            2 => gain.data[4] = 5,
            3 => gain.data[24..28].copy_from_slice(&(-60.1f32).to_le_bytes()),
            4 => gain.data[28..].copy_from_slice(&12.1f32.to_le_bytes()),
            5 => gain.data[28..].copy_from_slice(&f32::NAN.to_le_bytes()),
            6 => bad.properties.get_mut(&1).unwrap().scalar = PropertyValue::Integer(0),
            _ => replace_number(bad.payload.as_mut().unwrap(), "ssag_hot_switch", json!(2.0))?,
        }
        assert!(fields(&bad).is_none(), "fault {fault}");
    }
    let (library, _) = super::super::super::tests::samples()?;
    let input = Example {
        reference: Pin {
            program: 1,
            side: 'B',
            sha256: "0".repeat(64),
        },
        effect: source,
    };
    let bank = |settings: Value| {
        serde_json::from_value::<Bank>(json!({
            "algorithm":name,"settings":settings,"controls":{"Drive":42}
        }))
    };
    let next = input.effect('B', &bank(json!({}))?, &library.profile)?;
    assert!(next.assignments == input.effect.assignments);
    assert!(next.properties == input.effect.properties);
    let output = bank(json!({"output_gain_db": -2}))?;
    assert!(input.effect('B', &output, &library.profile).is_err());

    let mut delay = example("Mod Delay", &LAYOUTS["Mod Delay"])?;
    let allowed = |e: &Effect| payload_controls("Mod Delay", 'A', e, e.payload.as_ref().unwrap());
    let candidates = allowed(&delay).unwrap();
    let mut changed = delay.clone();
    for label in ["Delay A", "Delay B"] {
        let knob = &candidates[label];
        knob.apply(&mut changed, knob.value(&ControlValue::Number(123.))?)?;
    }
    let fresh = allowed(&changed).unwrap();
    for label in ["Delay A", "Delay B"] {
        fresh[label].apply(&mut changed, candidates[label].original)?;
    }
    assert!(changed == delay);
    replace_number(
        delay.payload.as_mut().unwrap(),
        "dlya_start_exp",
        json!(-1.0),
    )?;
    assert!(allowed(&delay).is_none());
    let mut vox = example("Quadravox", &LAYOUTS["Quadravox"])?;
    replace_number(vox.payload.as_mut().unwrap(), "Quant", json!(0))?;
    assert!(payload_controls("Quadravox", 'A', &vox, vox.payload.as_ref().unwrap()).is_none());
    let mut flex = example("PitchFlex", &LAYOUTS["PitchFlex"])?;
    let allowed = |e: &Effect| payload_controls("PitchFlex", 'B', e, e.payload.as_ref().unwrap());
    assert_eq!(allowed(&flex).unwrap()["Manual Shift"].key, "pedal");
    replace_number(flex.payload.as_mut().unwrap(), "pedal", json!(1.1))?;
    assert!(allowed(&flex).is_none());
    Ok(())
}

#[test]
fn discrepant_expression_endpoints_and_mode_dependent_knobs_stay_locked() -> Result<()> {
    let name = "MicroPitch";
    let mut e = example(name, &LAYOUTS[name])?;
    let available = |e: &Effect, side| {
        payload_controls(name, side, e, e.payload.as_ref().unwrap()).unwrap_or_default()
    };
    let fields = available(&e, 'B');
    assert_eq!(fields["Mix"].key, "mmix");
    assert_eq!(fields["Mod Depth"].key, "mdpt");
    assert_eq!(fields["Shape"].key, "shape");
    for label in ["Delay B", "Pitch B", "Mod Rate"] {
        assert!(!fields.contains_key(label), "{label}");
    }
    assert!(available(&e, 'A').is_empty());
    let before = e.clone();
    let untouched = std::str::from_utf8(before.payload.as_ref().unwrap())?;
    fields["Tone"].apply(&mut e, 20.)?;
    assert!(e.assignments == before.assignments);
    assert_eq!(
        std::str::from_utf8(e.payload.as_ref().unwrap())?,
        untouched.replace(r#""tone":-100.0"#, r#""tone":20.0"#)
    );
    for key in ["dlyb_start_exp", "dlyb_end_exp", "shape"] {
        let mut altered = before.clone();
        let raw = altered.payload.as_mut().unwrap();
        let mut fields = Buffer::algorithm(raw)?;
        fields.remove(key);
        *raw = serde_json::to_vec(&fields)?;
        assert!(available(&altered, 'B').is_empty(), "{key}");
    }
    Ok(())
}

#[test]
fn a_conflicting_record_or_unverified_mode_cannot_unlock_an_unassigned_knob() -> Result<()> {
    let mut ring = example("RingMod", &LAYOUTS["RingMod"])?;
    replace_number(ring.payload.as_mut().unwrap(), "type", json!(1.0))?;
    assert!(payload_controls("RingMod", 'A', &ring, ring.payload.as_ref().unwrap()).is_none());
    let name = "Undulator";
    let valid = example(name, &LAYOUTS[name])?;
    let available = |e: &Effect, side| {
        payload_controls(name, side, e, e.payload.as_ref().unwrap()).unwrap_or_default()
    };
    assert!(available(&valid, 'A').is_empty());
    for fault in 0..10 {
        let mut bad = valid.clone();
        match fault {
            0 => bad.assignments.push(bad.assignments[0].clone()),
            1 => {
                bad.assignments.pop();
            }
            2 => bad.assignments[0].target = "tjknobs-knob8".into(),
            3 => bad.assignments[0].data[4] = 6,
            4 => bad.assignments[0].data[13] = 1,
            5 => bad.assignments[0].data[23] = 0,
            6 => bad.assignments[0].data[28..].copy_from_slice(&1.1f32.to_le_bytes()),
            7 => bad.assignments[0].kind ^= 1,
            8 => bad.code += 1,
            _ => bad.assignments[0].target = "other".into(),
        }
        assert!(available(&bad, 'B').is_empty(), "fault {fault}");
    }
    for (key, value) in [
        ("version", json!("9")),
        ("product_id", json!("unknown")),
        ("tsyn", json!(true)),
        ("slow_mode", json!(1)),
        ("brake", json!(1)),
        ("sped", json!(null)),
        ("sped", json!(false)),
    ] {
        let mut bad = valid.clone();
        let raw = bad.payload.as_mut().unwrap();
        let mut map = Buffer::algorithm(raw)?;
        map.insert(key.to_owned(), value);
        *raw = serde_json::to_vec(&map)?;
        assert!(available(&bad, 'B').is_empty(), "{key}");
    }
    let mut linked = valid;
    let raw = linked.payload.as_mut().unwrap();
    let mut map = Buffer::algorithm(raw)?;
    map.insert("dpth_end_exp".into(), json!(0.2));
    *raw = serde_json::to_vec(&map)?;
    assert!(!available(&linked, 'B').contains_key("Depth"));
    Ok(())
}

#[test]
fn synced_effects_require_both_pinned_mode_flags_and_preserve_delays() -> Result<()> {
    for name in ["Digital Delay", "Reverse", "Shimmer"] {
        let p = &LAYOUTS[name];
        let source = example(name, p)?;
        let inspect = |s: &Effect| {
            payload_controls(name, p.side, s, s.payload.as_deref().unwrap()).unwrap_or_default()
        };
        let available = inspect(&source);
        assert!(!available.is_empty());
        for c in available.values() {
            assert!(p.independent.contains_key(c.key));
            assert!(!matches!(
                c.key,
                "dlya" | "dlyb" | "dlay" | "mspd" | "fbka" | "fbkb"
            ));
            assert!(
                c.value(&ControlValue::Number(c.range.endpoints()[0] + 0.000000001))
                    .is_err()
            );
        }
        let mut bad = source.clone();
        bad.properties.get_mut(&4).unwrap().scalar =
            PropertyValue::Integer(u32::from(!p.tempo_mode));
        assert!(inspect(&bad).is_empty());
        let mut bad = source.clone();
        let mut fields = Buffer::algorithm(bad.payload.as_ref().unwrap())?;
        fields.insert("tsyn".into(), json!(!p.payload_sync));
        bad.payload = Some(serde_json::to_vec(&fields)?);
        assert!(inspect(&bad).is_empty());
        let mut bad = source.clone();
        bad.assignments.pop();
        assert!(inspect(&bad).is_empty());
    }
    Ok(())
}

impl Effect {
    pub(in crate::h90) fn synthetic_taper(name: &str) -> Result<Effect> {
        let p = &LAYOUTS[name];
        let mut initial = example(name, p)?;
        let raw = initial.payload.as_mut().unwrap();
        let mut fields = Buffer::algorithm(raw)?;
        fields.insert("bypa".into(), json!(false));
        fields.insert("bypt_normal".into(), json!(1));
        for key in [
            "bypa_normal",
            "expression_pedal",
            "in1_sens",
            "in2_sens",
            "out1_sens",
            "out2_sens",
            "killdry",
            "preset_mix",
            "tmpv",
        ]
        .into_iter()
        .chain(
            p.taper_metadata
                .as_ref()
                .unwrap()
                .iter()
                .map(String::as_str),
        ) {
            fields.insert(key.to_owned(), json!(0.5));
        }
        for row in serde_json::from_str::<Value>(include_str!(
            "../comparison/native_controls/profiles.json"
        ))?["effects"][name]["controls"]
            .as_array()
            .unwrap()
        {
            let key = row["saved"].as_str().unwrap();
            fields.insert(format!("{key}_denormalized_pretaper"), json!(0.25));
        }
        for (key, &index) in &p.test_only {
            fields[key] = json!(f64::from(numeric_domain(name, index).unwrap().4));
        }
        *raw = serde_json::to_vec(&fields)?;
        Ok(initial)
    }
}

#[test]
fn taper_layouts_never_grant_an_importable_field() -> Result<()> {
    let mut count = 0;
    for (name, p) in LAYOUTS.iter().filter(|(_, p)| !p.test_only.is_empty()) {
        let initial = Effect::synthetic_taper(name)?;
        let fields = Buffer::algorithm(initial.payload.as_deref().unwrap())?;
        assert!(
            payload_controls(name, p.side, &initial, initial.payload.as_deref().unwrap())
                .unwrap()
                .is_empty()
        );
        for (key, &index) in &p.test_only {
            count += 1;
            let mut expected = initial.clone();
            let mut tested = initial.clone();
            let high = numeric_domain(name, index).unwrap().5;
            replace_number(
                expected.payload.as_mut().unwrap(),
                key,
                json!(f64::from(high)),
            )?;
            assert_eq!(
                tested.preserved_taper_test(name, p.side, index, high),
                Some(key.as_str())
            );
            assert!(readback(tested)? == expected);
            for fault in 0..4 {
                let mut bad = initial.clone();
                let mut invalid = fields.clone();
                match fault {
                    0 => {
                        invalid.remove(&format!("{key}_denormalized_pretaper"));
                    }
                    1 => {
                        invalid.insert(format!("{key}_extra"), json!(0.5));
                    }
                    2 => {
                        bad.assignments.pop();
                    }
                    _ => {
                        invalid.insert(format!("{key}_denormalized_pretaper"), json!(1));
                    }
                }
                bad.payload = Some(serde_json::to_vec(&invalid)?);
                assert!(
                    bad.preserved_taper_test(name, p.side, index, high)
                        .is_none()
                );
            }
        }
    }
    assert_eq!(count, 10);
    Ok(())
}

#[test]
fn inactive_endpoints_remain_byte_exact_and_unassigned() -> Result<()> {
    for (name, key) in [
        ("DynaVerb", "hilv"),
        ("SpaceTime", "colr"),
        ("Flanger", "dlbs"),
        ("UltraTap", "tone"),
        ("Mod Delay", "dlya"),
    ] {
        let layout = &LAYOUTS[name];
        let mut original = example(name, layout)?;
        let with = |e: &Effect| {
            payload_controls(name, layout.side, e, e.payload.as_deref().unwrap())
                .unwrap_or_default()
        };
        let values = with(&original);
        let (_, c) = values.iter().find(|(_, c)| c.key == key).unwrap();
        let mut changed = original.clone();
        c.apply(&mut changed, c.range.endpoints()[1] as f32)?;
        let mut expected = original.clone();
        replace_number(
            expected.payload.as_mut().unwrap(),
            key,
            json!(c.range.endpoints()[1]),
        )?;
        assert!(readback(changed)? == expected);
        let mut fields = Buffer::algorithm(original.payload.as_deref().unwrap())?;
        fields.insert(format!("{key}_extra"), json!(0.125));
        original.payload = Some(serde_json::to_vec(&fields)?);
        assert!(with(&original).values().all(|c| c.key != key));
    }
    Ok(())
}

#[test]
fn removing_a_group_keeps_its_decimal_or_applies_one_checked_whole_input() -> Result<()> {
    use crate::h90::source::tone::native::{native_assignment, tests::samples};
    let (lib, _) = samples()?;
    let rules: Value = serde_json::from_str(include_str!("assignments.json"))?;
    let mut count = 0;
    for rule in rules
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v[2].get("raw").is_some())
    {
        count += 1;
        let name = rule[0].as_str().unwrap();
        let label = rule[1].as_str().unwrap();
        let key = rule[2]["key"].as_str().unwrap();
        let layout = &LAYOUTS[name];
        let mut source = example(name, layout)?;
        let mut fields = Buffer::algorithm(source.payload.as_deref().unwrap())?;
        fields.insert("preset_name".into(), json!("Synthetic"));
        fields.insert(key.into(), json!(11.875));
        source.payload = Some(serde_json::to_vec(&fields)?);
        let object = legacy_knobs(name, &source, &fields).unwrap()[key];
        let action = if layout.controllers[key].len() == 1 {
            json!({"remove":true})
        } else {
            json!({"remove_all":true})
        };
        let apply = |effect: &Effect, setting: Option<f64>| -> Result<Effect> {
            let mut bank: Bank = serde_json::from_value(
                json!({"algorithm":name,"reference":1,"assignments":{(label):action}}),
            )?;
            if let Some(value) = setting {
                bank.controls
                    .insert(label.into(), ControlValue::Number(value));
            }
            let mut next = effect.clone();
            native_assignment::revise(&mut next, layout.side, &bank, &lib.profile)?;
            Ok(next)
        };
        let mut expected = source.clone();
        expected.assignments.retain(|r| r.target != object);
        assert!(apply(&source, None)? == expected);
        replace_number(expected.payload.as_mut().unwrap(), key, json!(42.))?;
        assert!(apply(&source, Some(42.))? == expected);
        for invalid in [-1., 0.5, rule[2]["raw"]["max"].as_f64().unwrap() + 1.] {
            assert!(apply(&source, Some(invalid)).is_err());
        }
        for issue in 0..7 {
            let mut bad = source.clone();
            let mut data = fields.clone();
            match issue {
                0 => {
                    data.insert("tsyn".into(), json!(true));
                }
                1 => {
                    bad.properties.get_mut(&4).unwrap().scalar = PropertyValue::Integer(1);
                }
                2 => {
                    data.insert(format!("{key}_denormalized_pretaper"), json!(0.3));
                }
                3 => {
                    data.insert(format!("{key}_start_exp"), json!(0.3));
                }
                4 => {
                    data.remove("preset_name");
                }
                5 => {
                    bad.assignments.pop();
                }
                _ => {
                    data.insert(key.into(), json!(9));
                }
            }
            bad.payload = Some(serde_json::to_vec(&data)?);
            assert!(
                apply(&bad, Some(42.)).is_err(),
                "{name}.{label} fault {issue}"
            );
        }
    }
    assert_eq!(count, 12);
    Ok(())
}

#[test]
fn unmap_only_an_exact_controller_set_and_validate_the_new_knob_setting() -> Result<()> {
    use crate::h90::source::tone::native::{native_assignment, tests::samples};
    let (library, _) = samples()?;
    for (name, label, key, single) in [
        ("Filter Pong", "Delay A", "dlya", true),
        ("Flanger", "Intensity", "itsy", false),
    ] {
        let layout = &LAYOUTS[name];
        let mut initial = example(name, layout)?;
        if single {
            replace_number(initial.payload.as_mut().unwrap(), key, json!(30.0))?;
        }
        let payload = Buffer::algorithm(initial.payload.as_deref().unwrap())?;
        let object = legacy_knobs(name, &initial, &payload).unwrap()[key];
        let compare = |source: &Effect, action: Value, setting: Option<f64>| -> Result<Effect> {
            let mut bank: Bank = serde_json::from_value(json!({"algorithm":name,"reference":1,
                "assignments":{(label):action}}))?;
            if let Some(n) = setting {
                bank.controls.insert(label.into(), ControlValue::Number(n));
            }
            let mut candidate = source.clone();
            native_assignment::revise(&mut candidate, layout.side, &bank, &library.profile)?;
            Ok(candidate)
        };
        let one = json!({"remove":true});
        let group = json!({"remove_all":true});
        let (valid, other) = if single { (one, group) } else { (group, one) };
        assert!(compare(&initial, other, None).is_err());
        assert!(compare(&initial, valid.clone(), Some(-1000.)).is_err());
        let result = compare(&initial, valid.clone(), single.then_some(40.))?;
        assert!(
            result
                .assignments
                .iter()
                .eq(initial.assignments.iter().filter(|r| r.target != object))
        );
        let mut expected = payload;
        if single {
            expected[key] = json!(40.);
        }
        assert_eq!(
            Buffer::algorithm(result.payload.as_deref().unwrap())?,
            expected
        );
        let mut bad = initial.clone();
        bad.assignments[0].data[0] ^= 1;
        assert!(compare(&bad, valid.clone(), None).is_err());
        let mut unknown = initial.clone();
        let mut data = Buffer::algorithm(unknown.payload.as_deref().unwrap())?;
        data.insert(format!("{key}_unknown"), json!(0.5));
        unknown.payload = Some(serde_json::to_vec(&data)?);
        assert!(compare(&unknown, valid, None).is_err());
    }
    Ok(())
}

#[test]
fn private_positions_require_a_stable_pin_and_the_entire_independent_layout() -> Result<()> {
    use super::super::super::tests::samples;
    for (name, label, key) in [
        ("Sculpt", "Compressor", "cmpr"),
        ("EQ Compressor", "Treble", "trbl"),
        ("EQ Compressor", "Compressor", "comp"),
        ("CrushStation", "Sustain", "sstn"),
        ("PitchFlex", "Toe A", "toea"),
        ("PitchFlex", "Toe B", "toeb"),
    ] {
        let layout = &LAYOUTS[name];
        let (mut lib, _) = samples()?;
        let original = example(name, layout)?;
        let pin = Pin {
            program: 1,
            side: layout.side,
            sha256: "a".repeat(64),
        };
        let mut doc = json!({"format":"rigzen.h90.draft","version":1,"name":"Synthetic",
            "routing":"parallel","a":{"algorithm":"Room","reference":3}});
        let bank = if layout.side == 'A' { "a" } else { "b" };
        doc[bank] = json!({"algorithm":name,"reference":pin,"controls":{label:{"measured":2.}}});
        lib.examples.insert(
            name.into(),
            vec![Example {
                reference: pin,
                effect: original.clone(),
            }],
        );
        let bytes = serde_json::to_vec(&doc)?;
        let draft = lib.compile(&bytes, None)?;
        assert!(draft.guarded_position);
        assert_eq!(draft.report["requires_live_position_exercise"], true);
        assert_eq!(draft.report["device_write_allowed"], false);
        let compiled = &draft.program.effects[usize::from(layout.side == 'B')];
        let mut expected = original.clone();
        replace_number(expected.payload.as_mut().unwrap(), key, json!(2.))?;
        assert!(compiled == &expected);
        assert!(
            lib.compile(draft.report["yaml"].as_str().unwrap().as_bytes(), None)?
                .program
                == draft.program
        );
        assert!(lib.compile(&bytes, Some(&[])).is_err());
        let mut stale = doc.clone();
        stale[bank]["reference"]["sha256"] = json!("b".repeat(64));
        assert!(lib.compile(&serde_json::to_vec(&stale)?, None).is_err());
        stale[bank]["reference"] = json!(1);
        assert!(lib.compile(&serde_json::to_vec(&stale)?, None).is_err());
        for value in [
            json!(2.),
            json!({"measured":2.,"position":0.25}),
            json!({"measured":2.00000001}),
            json!({"measured":2.,"other":1}),
        ] {
            let mut bad = doc.clone();
            bad[bank]["controls"][label] = value;
            assert!(lib.compile(&serde_json::to_vec(&bad)?, None).is_err());
        }
        let mut bad = original.clone();
        bad.assignments.clear();
        lib.examples.get_mut(name).unwrap()[0].effect = bad;
        assert!(lib.compile(&bytes, None).is_err());
        let mut bad = original;
        let mut payload = Buffer::algorithm(bad.payload.as_deref().unwrap())?;
        payload.insert(format!("{key}_start_exp"), json!(0.25));
        bad.payload = Some(serde_json::to_vec(&payload)?);
        lib.examples.get_mut(name).unwrap()[0].effect = bad;
        assert!(lib.compile(&bytes, None).is_err());
    }
    Ok(())
}

impl Effect {
    pub(in crate::h90) fn synthetic_legacy(name: &str) -> Result<Effect> {
        example(name, &LAYOUTS[name])
    }
}
