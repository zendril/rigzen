use super::*;
use crate::h90::{
    builder::{Ids, Object, working_recall},
    parse_native,
    source::tests::program,
    sysex,
};

#[test]
fn alternate_live_code_requires_the_entire_matching_side() -> Result<()> {
    let name = "Tape Echo";
    let layout = &PROFILES.effects[name];
    let mut effect = Effect::read(&parse_native(&program(false, None))?, 0)?;
    effect.code = 5964546;
    effect.objects.clear();
    let mut fields = Map::from_iter([
        ("algorithm_name".into(), json!(name)),
        ("product_id".into(), json!(layout.product)),
        ("version".into(), json!(layout.version)),
    ]);
    let mut controls = vec![];
    for (i, entry) in layout.controls.iter().enumerate() {
        let value = json!(i as f64 + 0.25);
        fields.insert(entry.saved.clone().unwrap(), value.clone());
        controls.push(Control {
            address: [1, GROUP, i as u32],
            key: entry.key.clone(),
            object: entry.object.clone(),
            value,
            display: None,
            label: None,
            has_mapping: false,
            midi_cc: None,
        });
    }
    assert!(!layout.matches(&effect, Some(&fields), name));
    assert!(legacy_knobs(name, &effect, &fields).is_none());
    assert!(live_variant(&effect, Some(&fields), name, 0, &controls)?.is_none());
    let read = |rows: &[Control], saved: &Map<String, Value>| {
        live_variant(&effect, Some(saved), name, 1, rows)
    };
    assert_eq!(read(&controls, &fields)?.unwrap().len(), 10);
    assert!(read(&controls[..9], &fields).is_err());
    let mut stale = fields.clone();
    stale.insert("version".into(), json!("unknown"));
    assert!(read(&controls, &stale).is_err());
    controls[0].value = json!(0.5);
    assert!(read(&controls, &fields).is_err());
    controls[0].value = json!(0.25);
    controls[9].key = Some("other".into());
    assert!(read(&controls, &fields).is_err());
    Ok(())
}

#[test]
fn one_float_step_is_a_difference_and_unknown_addresses_are_never_equal() -> Result<()> {
    let raw = program(false, None);
    let saved = parse_native(&raw)?;
    let ids = Ids::read(&raw)?.0;
    let frame = working_recall(
        "synthetic",
        std::iter::once((&ids, saved.name.as_str())),
        &raw,
        1,
        None,
        &[],
        |_| {},
    )?;
    let mut work = sysex::inspect(&frame)?.working.unwrap();
    let compare = |working: &Working| native_controls(&saved, working, ["Room", "Thru"]);
    let result = compare(&work)?;
    assert_eq!(result["complete"], true);
    assert_eq!(result["matched"], 10);
    assert!(result["counts"]["precision"].as_u64().unwrap() > 0);
    assert_eq!(result["sides"]["B"]["controls"], json!([]));
    let index = work
        .controls
        .iter()
        .position(|c| c.address == [0, 6, 1])
        .unwrap();
    let knob = &mut work.controls[index];
    knob.value = json!((knob.value.as_f64().unwrap() as f32).next_up());
    let result = compare(&work)?;
    assert_eq!(result["complete"], false);
    assert_eq!(result["counts"]["mismatches"], 1);
    work.controls[index].key = Some("other".into());
    assert_eq!(compare(&work)?["counts"]["unmapped"], 1);
    work.controls[index].address[0] = 1;
    assert_eq!(compare(&work)?["counts"]["unmapped"], 2);
    work.controls.push(work.controls[index].clone());
    assert!(compare(&work).is_err());
    work.controls.pop();
    work.id.clear();
    assert!(compare(&work).is_err());
    Ok(())
}

#[test]
fn registered_objects_require_type_address_and_key_and_ignore_display_rounding() -> Result<()> {
    let layout: Layout = serde_json::from_value(json!({"code":0,
        "controls":[{"object":"tone-obj","key":"tone","saved":"tone-obj","kind":"float"}]}))?;
    let mut effect = Effect::read(&parse_native(&program(false, None))?, 0)?;
    effect.code = 0;
    effect.payload = None;
    effect.objects = vec![Object {
        name: "tone-obj".to_owned(),
        properties: vec![(2, 3, 0), (0, 1, 0.25_f32.to_bits())],
    }];
    assert!(layout.matches(&effect, None, "Example"));
    let mut knob = Control {
        address: [1, GROUP, 0],
        key: Some("tone".into()),
        object: "tone-obj".into(),
        value: json!(0.25),
        display: Some("0.3".into()),
        label: None,
        has_mapping: false,
        midi_cc: None,
    };
    let compare = |c: &Control| {
        let mut rows = Rows::default();
        layout.read(
            1,
            &effect,
            None,
            &mut BTreeMap::from([(c.address[2], c)]),
            &BTreeMap::from([(c.address, BTreeMap::from([(1, 0), (2, 0), (4, 0)]))]),
            &mut rows,
        );
        rows
    };
    assert_eq!(compare(&knob).exact, 1);
    for mode in [None, Some(BTreeMap::from([(1, 0), (2, 1), (4, 0)]))] {
        let mut rows = Rows::default();
        let modes = mode
            .clone()
            .into_iter()
            .map(|m| (knob.address, m))
            .collect();
        layout.read(
            1,
            &effect,
            None,
            &mut BTreeMap::from([(0, &knob)]),
            &modes,
            &mut rows,
        );
        assert_eq!(rows.unmapped, usize::from(mode.is_none()));
        assert_eq!(rows.mismatches, usize::from(mode.is_some()));
    }
    knob.value = json!(0);
    assert_eq!(compare(&knob).unmapped, 1);
    knob.value = json!(0.2500001f32);
    assert_eq!(compare(&knob).mismatches, 1);
    knob.object = "wrong-obj".into();
    assert_eq!(compare(&knob).unmapped, 1);
    knob.object = "tone-obj".into();
    knob.key = None;
    assert_eq!(compare(&knob).unmapped, 1);
    knob.key = Some("tone".into());
    knob.address[2] = 1;
    assert_eq!(compare(&knob).unmapped, 1);
    Ok(())
}

#[test]
fn the_same_scalar_never_masks_a_changed_position() -> Result<()> {
    let layout: Layout = serde_json::from_value(json!({"code":0,
        "controls":[{"object":"amount-obj","key":"amount","saved":"amount-obj","kind":"float"}]}))?;
    let mut effect = Effect::read(&parse_native(&program(false, None))?, 0)?;
    effect.code = 0;
    effect.payload = None;
    effect.objects = vec![Object {
        name: "amount-obj".into(),
        properties: vec![(0, 1, 30.0_f32.to_bits()), (1, 1, 0.625_f32.to_bits())],
    }];
    let mut knob = Control {
        address: [0, GROUP, 0],
        key: Some("amount".into()),
        object: "amount-obj".into(),
        value: json!(30.0),
        display: Some("30".into()),
        label: None,
        has_mapping: false,
        midi_cc: None,
    };
    let compare = |knob: &Control, position: f32| {
        let modes = BTreeMap::from([(knob.address, BTreeMap::from([(1, position.to_bits())]))]);
        let mut rows = Rows::default();
        layout.read(
            0,
            &effect,
            None,
            &mut BTreeMap::from([(0, knob)]),
            &modes,
            &mut rows,
        );
        rows
    };
    let result = compare(&knob, 0.625);
    assert_eq!(
        (
            result.exact,
            result.scalar_matches,
            result.linked_mismatches
        ),
        (1, 1, 0)
    );
    for position in [0.625_f32.next_up(), 0.25] {
        let result = compare(&knob, position);
        assert_eq!(
            (
                result.exact,
                result.mismatches,
                result.scalar_matches,
                result.linked_mismatches
            ),
            (0, 1, 1, 1)
        );
        assert_eq!(result.data[0]["scalar_status"], "exact");
        assert_eq!(result.data[0]["status"], "mismatch");
        assert_eq!(result.data[0]["linked"]["position"]["status"], "mismatch");
    }
    knob.value = json!(31.0);
    let result = compare(&knob, 0.625);
    assert_eq!(
        (
            result.scalar_mismatches,
            result.linked_mismatches,
            result.mismatches
        ),
        (1, 0, 1)
    );
    assert_eq!(result.data[0]["linked"]["position"]["status"], "exact");
    let both = compare(&knob, 0.25);
    assert_eq!(result.data[0]["reason"], "scalar_with_matching_position");
    assert_eq!(both.data[0]["reason"], "scalar_and_linked_difference");
    assert_eq!(both.data[0]["scalar_status"], "mismatch");
    assert_eq!(both.data[0]["linked"]["position"]["status"], "mismatch");
    assert_eq!(
        (
            both.scalar_mismatches,
            both.linked_mismatches,
            both.mismatches
        ),
        (1, 1, 1)
    );
    Ok(())
}

#[test]
fn active_tempo_and_a_missing_saved_key_do_not_mask_a_difference() -> Result<()> {
    let layout: Layout = serde_json::from_value(json!({"code":0,"controls":[
        {"object":"delay-obj","key":"delay","saved":"delay-obj","kind":"float"},
        {"object":"preview-obj","key":"preview","kind":"integer"}]}))?;
    let mut effect = Effect::read(&parse_native(&program(false, None))?, 0)?;
    effect.code = 0;
    effect.payload = None;
    effect.objects = vec![Object {
        name: "delay-obj".into(),
        properties: vec![(0, 1, 250f32.to_bits()), (2, 3, 7)],
    }];
    for bank in 0..=1 {
        let make = |i, key: &str, value| Control {
            address: [bank, GROUP, i],
            key: Some(key.into()),
            object: format!("{key}-obj"),
            value,
            display: None,
            label: Some(key.into()),
            has_mapping: false,
            midi_cc: None,
        };
        let delay = make(0, "delay", json!(250f32.next_up()));
        let preview = make(1, "preview", json!(0));
        for (saved_mode, working_mode, subdivision, expected) in [
            (1, 1, 7, "synced_scalar_with_matching_subdivision"),
            (0, 1, 7, "scalar_difference"),
            (1, 0, 7, "scalar_difference"),
            (1, 1, 8, "scalar_and_linked_difference"),
        ] {
            effect.properties.get_mut(&4).unwrap().scalar = PropertyValue::Integer(saved_mode);
            let mut rows = Rows::default();
            layout.read(
                bank,
                &effect,
                None,
                &mut BTreeMap::from([(0, &delay), (1, &preview)]),
                &BTreeMap::from([(
                    delay.address,
                    BTreeMap::from([(2, subdivision), (4, working_mode)]),
                )]),
                &mut rows,
            );
            assert_eq!(rows.data[0]["reason"], expected);
            assert_eq!(rows.data[0]["adjacent_float"], true);
            assert_eq!(rows.data[1]["reason"], "no_saved_knob");
            assert_eq!(rows.data[1]["working"], 0);
            assert_eq!((rows.exact, rows.mismatches, rows.unmapped), (0, 1, 1));
        }
    }
    Ok(())
}

#[test]
fn registered_legacy_profiles_bind_product_version_and_index() -> Result<()> {
    let profile = &PROFILES.effects["Hall"];
    let mut effect = Effect::read(&parse_native(&program(false, None))?, 0)?;
    effect.code = 6160654;
    let mut data = json!({
        "algorithm_name":"Hall",
        "product_id":"com.eventide.h9.hall",
        "version":"3",
        "mmix":19.75, "dcay":0.6, "size":45.5, "ldcy":3.0, "hdcy":4.0,
        "pdly":7.0, "lolv":1.0, "mdlv":2.0, "hilv":8.0, "mod_":5.0
    });
    let records = [
        ("mmix", 10, 19.75),
        ("dcay", 9, 0.6),
        ("size", 8, 45.5),
        ("ldcy", 1, 3.),
        ("hdcy", 2, 4.),
        ("pdly", 7, 7.),
        ("lolv", 6, 1.),
        ("mdlv", 4, 2.),
        ("hilv", 5, 8.),
        ("mod_", 3, 5.),
    ];
    let mut controls = records
        .into_iter()
        .enumerate()
        .map(|(i, (key, object, value))| Control {
            address: [0, GROUP, i as u32],
            object: format!("tjknobs-knob{object}"),
            key: Some(key.into()),
            value: json!(value as f32),
            label: None,
            display: None,
            has_mapping: false,
            midi_cc: None,
        })
        .collect::<Vec<_>>();
    let compare = |controls: &[Control], data: &Value| {
        let mut rows = Rows::default();
        let mut indexed = controls.iter().map(|c| (c.address[2], c)).collect();
        profile.read(
            0,
            &effect,
            data.as_object(),
            &mut indexed,
            &BTreeMap::new(),
            &mut rows,
        );
        assert!(indexed.is_empty());
        rows
    };
    assert!(profile.matches(&effect, data.as_object(), "Hall"));
    let first = compare(&controls, &data);
    assert_eq!((first.exact, first.precision, first.unmapped), (9, 1, 0));
    controls[0].address[2] = 1;
    controls[1].address[2] = 0;
    assert_eq!(compare(&controls, &data).unmapped, 2);
    data["version"] = json!("4");
    assert!(!profile.matches(&effect, data.as_object(), "Hall"));
    data["version"] = json!("3");
    data["product_id"] = json!("other");
    assert!(!profile.matches(&effect, data.as_object(), "Hall"));
    Ok(())
}

#[test]
fn the_extended_rotary_layout_cannot_match_the_standalone_revision() -> Result<()> {
    let expected = &PROFILES.effects["Rotary"];
    let standalone = BOOK.named("Rotary").unwrap();
    let mut effect = Effect::read(&parse_native(&program(false, None))?, 0)?;
    let fields = json!({
        "algorithm_name": "Rotary",
        "product_id": standalone.product,
        "version": standalone.version
    });
    effect.code = standalone.code;
    assert!(!expected.matches(&effect, fields.as_object(), "Rotary"));
    effect.code = expected.code;
    assert!(expected.matches(&effect, fields.as_object(), "Rotary"));
    assert_eq!(expected.controls.len(), standalone.controls.len() + 1);
    let extra = expected.controls.last().unwrap();
    assert_eq!(extra.object, "pedal-obj");
    assert_eq!(extra.key.as_deref(), Some("Manual Mod"));
    assert_eq!(extra.saved.as_deref(), Some("pedal"));
    Ok(())
}

#[test]
fn supplemental_numeric_domains_require_observed_independent_object_keys() -> Result<()> {
    let assignments: Value =
        crate::source::change_document(include_bytes!("../../source/native_controls.json"))?;
    let domains: Value =
        crate::source::change_document(include_bytes!("../../source/display_objects.json"))?;
    for (name, model) in domains.as_object().unwrap() {
        let observed = &PROFILES.effects[name];
        assert!(observed.product.is_none() && observed.version.is_none());
        assert!(
            assignments[name]["codes"]
                .as_array()
                .unwrap()
                .contains(&json!(observed.code))
        );
        for (label, domain) in model["controls"].as_object().unwrap() {
            let key = assignments[name]["objects"][label].as_str().unwrap();
            assert_eq!(domain["kind"], "number");
            assert!(domain.get("requires").is_none());
            assert_eq!(
                observed
                    .controls
                    .iter()
                    .filter(|row| row.object == key
                        && row.saved.as_deref() == Some(key)
                        && row.kind == Kind::Float
                        && row.key.is_some())
                    .count(),
                1,
                "{name} {label}"
            );
        }
    }
    Ok(())
}

#[test]
fn profiles_declare_unique_recorded_slots_and_sources() -> Result<()> {
    crate::source::change_document::<Value>(include_bytes!("profiles.json"))?;
    assert_eq!(PROFILES.version, 1);
    assert_eq!(PROFILES.firmware, crate::firmware::H90);
    for (name, layout) in &PROFILES.effects {
        assert!(!name.is_empty() && !layout.controls.is_empty());
        assert_eq!(layout.product.is_some(), layout.version.is_some());
        let mut identities = BTreeSet::new();
        let mut sources = BTreeSet::new();
        for slot in &layout.controls {
            assert!(!slot.object.is_empty());
            assert!(identities.insert((&slot.key, &slot.object)));
            if let Some(key) = &slot.saved {
                assert!(!key.is_empty() && sources.insert(key));
                if layout.product.is_some() {
                    let gate_threshold = matches!(
                        name.as_str(),
                        "CrushStation" | "EQ Compressor" | "PitchFuzz" | "Sculpt"
                    ) && slot.object == "threshold-obj"
                        && slot.key.as_deref() == Some("threshold")
                        && key == "gthr";
                    assert!(
                        slot.key.as_ref() == Some(key)
                            || slot.object.strip_suffix("-obj") == Some(key.as_str())
                            || gate_threshold,
                        "unreviewed saved key for {name} {}",
                        slot.object
                    );
                } else {
                    assert_eq!(key, &slot.object);
                }
            }
        }
    }
    Ok(())
}

#[test]
fn multiple_working_sources_are_bounded_and_never_authorize_ordinary_comparison() -> Result<()> {
    use crate::h90::{
        Buffer,
        comparison::{self, Comparison},
        sysex::wire,
    };
    let raw = program(false, Some(20));
    let saved = parse_native(&raw)?;
    let ids = Ids::read(&raw)?.0;
    let frame = working_recall(
        "synthetic",
        std::iter::once((&ids, saved.name.as_str())),
        &raw,
        1,
        None,
        &[],
        |_| {},
    )?;
    let reply = frame.split_inclusive(|b| *b == 0xf7).nth(1).unwrap();
    let mut limit = crate::MAX_INPUT_BYTES;
    let (_, body) = wire::decode(reply, &mut limit)?;
    let b = Buffer(&body);
    let program = b.required(b.payload(0x15)?, 0)?;
    let control = b
        .tables(program, 1, 1024)?
        .into_iter()
        .find(|&c| b.byte(c, 1).unwrap() == 6 && b.uint(c, 2).unwrap() == 0)
        .unwrap();
    let link = b.field_pos(control, 4, 4)?.unwrap();
    let first = b.read::<36>(b.follow(link)? + 4)?;
    let mut second = first;
    second[4] ^= 4;
    let read = |count: u32, extra: [u8; 36]| {
        let mut data = body.clone();
        let offset = (data.len() - link) as u32;
        data[link..link + 4].copy_from_slice(&offset.to_le_bytes());
        data.extend(count.to_le_bytes());
        data.extend(first);
        data.extend(extra);
        sysex::inspect(&wire::frame_body(1, 0x15, data))
    };
    let report = read(2, second)?;
    let w = report.working.as_ref().unwrap();
    let address = [0, 6, 0];
    assert_eq!(w.tables.multiple_mappings[&address], [first, second]);
    assert!(!w.tables.mappings.contains_key(&address));
    let target = w.controls.iter().find(|r| r.address == address).unwrap();
    assert!(target.has_mapping && target.midi_cc.is_none());
    assert!(matches!(
        comparison::from_inputs(Some(&saved), Some(&report)),
        Some(Comparison::Unavailable {
            reason: "multiple_controller_mappings"
        })
    ));
    assert!(!comparison::performance::compare(&saved, w).supported_fields_match);
    assert_eq!(native_controls(&saved, w, ["Room", "Thru"])?["matched"], 10);
    assert!(read(0, second).is_err());
    assert!(read(3, second).is_err());
    assert!(read(5, second).is_err());
    assert!(read(2, first).is_err());
    let mut invalid = second;
    invalid[0] = 7;
    assert!(read(2, invalid).is_err());
    let mut invalid = second;
    invalid[28..32].copy_from_slice(&f32::INFINITY.to_le_bytes());
    assert!(read(2, invalid).is_err());
    Ok(())
}
