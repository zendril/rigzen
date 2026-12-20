use super::super::tests::{effect, readback};
use super::*;

fn example(name: &str, profile: &Layout) -> Result<Effect> {
    let book: Value =
        serde_json::from_str(include_str!("../comparison/native_controls/profiles.json"))?;
    let layout = &book["effects"][name];
    assert_eq!(layout["code"], profile.code, "{name}");
    let mut source = effect(profile.code)?;
    let mut payload = json!({"algorithm_name":name,"product_id":layout["product"],
        "version":layout["version"],"slow_mode":false,"tsyn":false});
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
    for (label, key) in &profile.fields {
        let domain = range(name, label, key).unwrap();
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
        assert_eq!(fields.len(), p.fields.len(), "{name}");
        let original = start.clone();
        for (label, c) in &fields {
            assert_eq!(c.key, p.fields[*label]);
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
    assert_eq!(permitted.len(), 5);
    for key in ["mmix", "ssag", "cntr", "gthr", OUTPUT] {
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
    for label in [
        "Delay B",
        "Pitch B",
        "Mix",
        "Mod Rate",
        "Shape",
        "Mod Depth",
    ] {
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
