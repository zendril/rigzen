//! Independently encoded, synthetic CorOS controls. No device requests.
use rigzen_core::{
    Rig,
    capture::Qc,
    qc::{catalog::range, parse_binary},
    recipe::Recipe,
    stage::Device,
};
use serde_json::{Value, json};

#[path = "support/qc.rs"]
mod fixture;
use fixture::{bytes, grid_with_extra, value};

fn float(n: f32) -> Vec<u8> {
    let mut v = vec![0x15];
    v.extend(n.to_le_bytes());
    bytes(5, &v)
}

fn block(model: u32, params: impl IntoIterator<Item = Vec<u8>>) -> Vec<u8> {
    let mut b = value(1, model);
    for p in params {
        b.extend(bytes(2, &p));
    }
    b
}

#[test]
fn missing_scene_colors_are_distinct_from_an_invalid_master_level() {
    let mut data = fixture::grid(0.5, 8);
    let patch = Rig::inspect(Some(&data), None)
        .unwrap()
        .qc_patch(None)
        .unwrap();
    assert!(patch["qc"]["scene_colors"].is_null());
    assert!(
        patch["coverage"]["gaps"]
            .as_array()
            .unwrap()
            .contains(&json!("scene_colors"))
    );
    data.push(0x2d);
    data.extend(f32::NAN.to_le_bytes());
    assert!(parse_binary(&data).is_err());
}

fn cab(balance: f32) -> Vec<u8> {
    grid_with_extra(0.8, 8, &[], false, |r, c| match (r, c) {
        (1, 2) => Some(block(
            32078,
            (0..=18).map(|i| match i {
                0 | 14 => float(1.),
                1 => bytes(5, &bytes(3, b"Synthetic A")),
                9 => bytes(5, &bytes(3, b"Synthetic B")),
                2 => float(0.75),
                3 => float(balance),
                6 | 8 => float(0.),
                10 => float(0.375),
                11 => float(0.5),
                _ => float(0.25),
            }),
        )),
        (2, 3) => Some(block(
            88888,
            [float(1.), bytes(5, &bytes(3, b"untrusted-string"))],
        )),
        _ => None,
    })
}

#[test]
fn stereo_cab_mics_balances_and_unscaled_levels_stay_distinct() {
    let raw = cab(0.25);
    let rig = Rig::inspect(Some(&raw), None).unwrap();
    let patch = rig.qc_patch(None).unwrap();
    let controls = &patch["qc"]["controls"];
    let get = |index: usize| &controls[format!("R2C3.param[{index}]")];
    for (i, expected) in [(0, true), (6, false), (8, false), (14, true)] {
        assert_eq!(get(i)["shared"], expected);
        assert_eq!(get(i)["recipe_covered"], false);
    }
    for (i, text) in [(1, "Synthetic A"), (9, "Synthetic B")] {
        assert_eq!(get(i)["shared"], text);
        assert_eq!(
            patch["dependencies"]["mic_selectors"][format!("R2C3.param[{i}]")],
            json!([text])
        );
    }
    for (i, raw) in [(2, 0.75), (10, 0.375)] {
        assert_eq!(get(i)["reason"], "unverified_cab_level_limits");
        assert_eq!(
            patch["coverage"]["catalog"]["unverified_scales"][format!("R2C3.param[{i}]")]["min"],
            "MIN_CABSIM_DB"
        );
        assert!(get(i)["shared"].is_null());
        assert_eq!(get(i)["native_shared"], json!({"float_value":raw}));
        assert!(range(32078, i).is_none());
    }
    assert_eq!(get(3)["name"], "BALANCE");
    assert_eq!(get(3)["shared"], -0.5);
    assert_eq!(get(11)["shared"], 0.);
    assert_eq!(range(12079, 3).unwrap().display(0.25), Some(2.5));
    assert_eq!(
        controls["R3C4.param[0]"]["native_shared"],
        json!({"float_value":1.0})
    );
    assert_eq!(
        controls["R3C4.param[1]"]["native_shared"],
        json!({"string_redacted":true})
    );
    assert!(!patch.to_string().contains("untrusted-string"));
    let mut recipe = Recipe::focused(&rig, Some("R2C3"), None).unwrap();
    let row = recipe
        .qc
        .as_mut()
        .unwrap()
        .controls
        .iter_mut()
        .find(|s| s.address == "R2C3.param[3]")
        .unwrap();
    row.value = 0.5;
    let plan = recipe.plan(&rig).unwrap();
    assert_eq!(
        recipe.stage(&rig, &plan.plan_id).unwrap().files[&Device::Qc].candidate,
        cab(0.75)
    );
}

#[test]
fn no_change_plan_exposes_untouched_and_unrepresented_positions() {
    let rig = Rig::inspect(Some(&cab(0.25)), None).unwrap();
    let recipe = Recipe::focused(&rig, Some("R4C7"), Some('C')).unwrap();
    let plan = recipe.plan(&rig).unwrap();
    assert_eq!(plan.unchanged, 1);
    assert!(plan.differences.is_empty());
    let scope = plan.qc_coverage.unwrap();
    assert_eq!(scope["complete_preset"], false);
    assert_eq!(scope["grid"]["blocks"], 3);
    assert_eq!(scope["grid"]["without_schema_1"], json!(["R3C4"]));
    assert_eq!(scope["grid"]["not_selected"], json!(["R2C3", "R3C4"]));
    assert_eq!(scope["grid"]["selected_rows"], 1);
    assert_eq!(scope["lanes"]["blocks"], 1);
    assert_eq!(scope["lanes"]["without_schema_1"], json!(["R3.mixer[0]"]));
    assert_eq!(scope["blocks"]["R3C4"]["unresolved_parameters"], 2);
    assert_eq!(scope["blocks"]["R4C7"]["available_rows"], 8);
    assert_eq!(scope["blocks"]["R4C7"]["recipe_parameters"], 1);
    assert_eq!(scope["blocks"]["R4C7"]["selected_rows"], 1);
    assert_eq!(
        rig.summary()["qc"]["schema_1"]["blocks"]["R2C3"]["available_rows"],
        9
    );
}

#[test]
fn offline_scales_are_model_specific_and_symbolic_skews_never_enter_recipes() {
    for (id, i, name, expected) in [
        (8, 5, "TRIM", 5.),
        (10, 0, "DISTORTION", 5.),
        (5011, 4, "MIX", 50.),
        (7024, 7, "OUTPUT", 0.),
        (1028, 2, "GAIN", 5.),
        (1139, 14, "6600 Hz", 5.),
        (12025, 4, "DISTANCE", 5.),
        (12036, 5, "POSITION", 5.),
        (32078, 4, "DISTANCE", 0.5),
        (18001, 0, "MIX", 50.),
        (24003, 1, "ATTACK", 505.),
        (6012, 18, "THRESHOLD", -37.5),
        (8012, 2, "PRE DELAY", 50.75),
    ] {
        let r = range(id, i).unwrap();
        assert_eq!(r.name, name);
        assert_eq!(r.display(0.5), Some(expected));
        assert!((r.normalize(expected).unwrap() - 0.5).abs() < 1e-7);
    }
    let data = grid_with_extra(0.8, 8, &[], false, |r, c| {
        (r == 1 && c == 4).then(|| block(24003, (0..10).map(|_| float(0.375))))
    });
    let rig = Rig::inspect(Some(&data), None).unwrap();
    let patch = rig.qc_patch(None).unwrap();
    for i in [5, 7] {
        assert!(range(24003, i).is_none());
        let key = format!("R2C5.param[{i}]");
        let entry = &patch["qc"]["controls"][&key];
        assert_eq!(entry["reason"], "unresolved_LOG_SKEW");
        let scale = &patch["coverage"]["catalog"]["unverified_scales"][&key];
        assert_eq!(scale["skew"], "LOG_SKEW");
        assert_eq!(scale["max"], if i == 5 { 10000 } else { 10 });
        assert_eq!(entry["native_shared"], json!({"float_value":0.375}));
        let mut draft = Recipe::focused(&rig, Some("R2C5"), None).unwrap();
        let rows = &mut draft.qc.as_mut().unwrap().controls;
        assert_eq!(rows.len(), 8);
        assert!(rows.iter().all(|s| s.address != key));
        rows[0].address = key;
        rows[0].control = entry["name"].as_str().unwrap().into();
        assert!(draft.plan(&rig).is_err());
    }
}

#[test]
fn explicit_zero_stomps_and_labels_are_separate_from_missing_evidence() {
    let mut data = grid_with_extra(0.5, 8, &[], false, |r, c| {
        (r == 0 && c == 0).then(|| block(5011, [float(0.25)]))
    });
    for i in 0..8 {
        data.extend(value(31, 7 - i));
    }
    data.extend(bytes(27, &value(4, 0)));
    data.extend(bytes(
        27,
        &[value(1, 3), value(2, 6), value(3, 2), value(4, 1)].concat(),
    ));
    data.extend(bytes(32, &bytes(2, b"First switch")));
    data.extend(bytes(34, &bytes(2, b"One")));
    data.extend(bytes(35, &value(2, 0)));
    let read = |v: &[u8]| Rig::inspect(Some(v), None).unwrap().qc_patch(None).unwrap();
    let patch = read(&data);
    let stomps = &patch["qc"]["stomps"];
    assert_eq!(patch["qc"]["scene_colors"]["H"], 0);
    assert_eq!(stomps["assignments"][0]["address"], "R1C1");
    assert_eq!(stomps["assignments"][0]["role"], "primary");
    assert_eq!(stomps["assignments"][0]["momentary"], false);
    assert_eq!(stomps["assignments"][1]["role"], "secondary");
    assert!(stomps["assignments"][1]["momentary"].is_null());
    assert_eq!(stomps["labels"]["0"], "First switch");
    assert_eq!(stomps["single_labels"]["0"], "One");
    assert_eq!(stomps["issues"], json!([]));
    for malformed in [value(4, 0), value(4, 90), value(2, u32::MAX), value(3, 8)] {
        let mut bad = data.clone();
        bad.extend(bytes(27, &malformed));
        let patch = read(&bad);
        assert_eq!(
            patch["qc"]["stomps"]["assignments"][2]["status"],
            "unresolved"
        );
        assert!(
            patch["coverage"]["gaps"]
                .as_array()
                .unwrap()
                .contains(&json!("stomp_assignments"))
        );
    }
}

#[test]
fn malformed_values_and_dynamic_parameters_do_not_become_editable() {
    let mut p = float(0.5);
    p.extend(bytes(10, b"opaque"));
    let data = grid_with_extra(0.5, 8, &[], false, |r, c| {
        (r == 2 && c == 0).then(|| {
            block(
                24003,
                [
                    p.clone(),
                    [float(0.5), float(1.)].concat(),
                    [
                        value(4, 1),
                        float(1.),
                        bytes(5, &value(1, 0)),
                        float(0.5).repeat(6),
                    ]
                    .concat(),
                ],
            )
        })
    });
    let rig = Rig::inspect(Some(&data), None).unwrap();
    let patch = rig.qc_patch(None).unwrap();
    assert_eq!(
        patch["qc"]["controls"]["R3C1.param[0]"]["reason"],
        "dynamic_or_led_parameter"
    );
    assert_eq!(
        patch["qc"]["controls"]["R3C1.param[1]"]["native_table"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        patch["qc"]["controls"]["R3C1.param[2]"]["native_values"]["B"],
        json!({"int_value":0})
    );
    assert!(Recipe::focused(&rig, Some("R3C1"), None).is_err());
    assert!(!patch.to_string().contains("opaque"));
}

#[test]
fn exact_steps_only_and_first_scene_compared_to_last() {
    for (last, label) in [(0.5, Some("-24")), (0.51, None)] {
        let data = grid_with_extra(0.5, 8, &[], false, |r, c| {
            (r == 1 && c == 1).then(|| {
                block(
                    4003,
                    [[value(4, 1), float(0.25).repeat(7), float(last)].concat()],
                )
            })
        });
        let rig = Rig::inspect(Some(&data), None).unwrap();
        let patch = rig.qc_patch(Some('H')).unwrap();
        let entry = &patch["qc"]["controls"]["R2C2.param[0]"];
        assert_eq!(entry["values"]["H"], json!(label));
        assert_eq!(entry["native_values"].as_object().unwrap().len(), 1);
        let diff = rig.compare("A", "H").unwrap();
        let change = diff
            .changes
            .iter()
            .find(|d| d.address == "R2C2.param[0]")
            .unwrap();
        assert_eq!(change.after_label, label);
        assert_eq!(change.before_label, label.map(|_| "-12"));
        assert!(!change.recipe_covered);
    }
}

#[test]
fn original_reports_revalidate_as_a_whole_and_gain_new_offline_coverage() {
    let data = cab(0.25);
    let mut snapshot = parse_binary(&data).unwrap();
    snapshot.firmware = Some("4.1.0".into());
    snapshot.active_scene = Some('B');
    let slots:Vec<_>=(0..256).map(|i|json!({"position":i,"name":if i==20{"Example"}else{""},"has_key":i==20,"has_cloud_id":false,"is_readonly":false})).collect();
    let mut report = json!({"source":"live_working_grid","qc":snapshot,
        "session":{"device":"Quad Cortex","firmware":"4.1.0","dirty":false,"position":20,"active_scene":1,
            "directory":{"name":"Synthetic","slots":slots}}});
    let decode =
        |report: &Value| Qc::decode("test".into(), &serde_json::to_vec(report).unwrap(), &data);
    assert!(decode(&report).is_ok());
    report["qc"]
        .as_object_mut()
        .unwrap()
        .remove("catalog_revision");
    assert!(decode(&report).is_err());
    report["qc"]["parameters"]
        .as_object_mut()
        .unwrap()
        .retain(|key, _| !key.starts_with("R2C3."));
    report["qc"]["model_names"]
        .as_object_mut()
        .unwrap()
        .remove("R2C3");
    assert!(decode(&report).is_ok());
    report["qc"]["parameters"]["R4C7.param[0]"]["unit"] = json!("knob");
    assert!(decode(&report).is_err());
}

#[test]
fn extra_native_fields_unknown_models_and_missing_catalog_positions_are_distinct() {
    let data = grid_with_extra(0.5, 8, &[], false, |r, c| match (r, c) {
        (0, 1) => Some(block(
            18001,
            [float(0.75), float(0.33), float(0.5), float(0.625)],
        )),
        (0, 2) => Some(block(24003, [float(0.5)])),
        (0, 3) => Some(block(99100, [float(1.)])),
        _ => None,
    });
    let rig = Rig::inspect(Some(&data), None).unwrap();
    let patch = rig.qc_patch(None).unwrap();
    let entry = &patch["qc"]["controls"]["R1C2.param[3]"];
    assert_eq!(entry["reason"], "outside_catalog");
    assert_eq!(entry["recipe_covered"], false);
    assert_eq!(entry["native_shared"], json!({"float_value":0.625}));
    let evidence = &patch["coverage"]["catalog"];
    assert!(
        evidence["outside_catalog"]
            .as_array()
            .unwrap()
            .contains(&json!("R1C2.param[3]"))
    );
    assert_eq!(evidence["unknown_models"]["R1C4"], 99100);
    assert!(
        evidence["missing_parameters"]
            .as_array()
            .unwrap()
            .contains(&json!("R1C3.param[9]"))
    );
    assert!(
        evidence["missing_parameters"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| !p.as_str().unwrap().starts_with("R1C2."))
    );
    let scale = &evidence["unverified_scales"]["R1C2.param[1]"];
    assert_eq!(scale["steps"], 49);
    assert_eq!(scale["min"], -24);
    assert_eq!(scale["max"], 24);
    assert_eq!(scale["integer_display"], true);
    let pitch = &patch["qc"]["controls"]["R1C2.param[1]"];
    assert!(pitch["shared"].is_null());
    assert_eq!(pitch["reason"], "unverified_quantization");
    assert_eq!(
        Recipe::focused(&rig, Some("R1C2"), None)
            .unwrap()
            .qc
            .unwrap()
            .controls
            .len(),
        1
    );
}
