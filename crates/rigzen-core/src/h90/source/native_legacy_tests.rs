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
    let mut payload = json!({"algorithm_name":name,"product_id":layout["product"],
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
        let general = matches!(key.as_str(), HOT | OUTPUT);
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
fn every_legacy_field_round_trips_without_changing_any_controller_record() -> Result<()> {
    let _: Value = crate::source::change_document(include_bytes!("native_legacy.json"))?;
    for (name, p) in LAYOUTS.iter() {
        if let Some(model) = BOOK.named(name) {
            assert_eq!(name, "Rotary");
            assert_ne!(model.code, p.code);
        }
        if let Some(Profile::Json { fields, codes, .. }) = PROFILES.get(name)
            && codes.contains(&p.code)
        {
            assert!(
                fields
                    .iter()
                    .all(|(label, key)| p.fields.get(label) == Some(key)
                        || p.preserved_expression.contains(key))
            );
        }
        let mut start = example(name, p)?;
        let fields =
            payload_controls(name, p.side, &start, start.payload.as_ref().unwrap()).unwrap();
        assert_eq!(
            fields.len(),
            p.fields.len() + p.independent.len() + p.menus.len(),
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
    // Do not extrapolate the explicit Diatonic zero to a second schema.
    let mut other = example("Quadravox", &LAYOUTS["Quadravox"])?;
    replace_number(other.payload.as_mut().unwrap(), "Quant", json!(0.0))?;
    assert!(payload_controls("Quadravox", 'A', &other, other.payload.as_ref().unwrap()).is_none());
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
            .all(|c| matches!(c.key, "mmis" | "tone" | "dmod" | "smod"))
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
    assert_eq!(permitted.len(), 6);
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
    assert!(!candidates.contains_key("Delay A") && !candidates.contains_key("Delay B"));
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
    assert!(allowed(&flex).unwrap().values().all(|c| c.key != "pedal"));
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
