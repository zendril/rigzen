//! Synthetic native H90 tables. Offsets and control vector order differ
//! from the file editor fixtures so the reader has to follow references.
use base64::{Engine, engine::general_purpose::STANDARD};
use rigzen_core::{Rig, diff, recipe::Recipe};
use serde_json::{Value, json};

fn word(data: &mut [u8], offset: usize, n: u32) {
    data[offset..offset + 4].copy_from_slice(&n.to_le_bytes());
}

fn link(data: &mut [u8], offset: usize, to: usize) {
    word(data, offset, (to - offset) as u32)
}

fn table(data: &mut [u8], at: usize, shape: &[u16]) {
    let len = 2 * shape.len();
    for (i, v) in shape.iter().enumerate() {
        let p = at - len + 2 * i;
        data[p..p + 2].copy_from_slice(&v.to_le_bytes());
    }
    word(data, at, len as u32);
}
fn label(data: &mut [u8], from: usize, to: usize, s: &str) {
    link(data, from, to);
    word(data, to, s.len() as u32);
    data[to + 4..to + 4 + s.len()].copy_from_slice(s.as_bytes());
}
fn mapping(data: &mut [u8], i: usize, knob: u8, header: [u8; 16], endpoints: [f32; 4]) {
    let at = 464 + i * 96;
    link(data, 420 + i * 4, at);
    table(data, at, &[10, 44, 4, 8, 12]);
    label(data, at + 4, at + 44, &format!("tjknobs-knob{knob}"));
    word(data, at + 8, 1);
    data[at + 12..at + 28].copy_from_slice(&header);
    for (j, x) in endpoints.into_iter().enumerate() {
        word(data, at + 28 + j * 4, x.to_bits());
    }
}
fn example(parallel: bool, cc: Option<u8>) -> Vec<u8> {
    let mut d = vec![0; 1792];
    word(&mut d, 0, 16);
    table(&mut d, 16, &[12, 20, 4, 8, 12, 16]);
    link(&mut d, 20, 96);
    let base = if parallel {
        table(&mut d, 96, &[26, 28, 8, 12, 0, 16, 20, 7, 0, 0, 0, 0, 24]);
        d[103] = 1;
        104
    } else {
        table(&mut d, 96, &[26, 24, 4, 8, 0, 12, 16, 0, 0, 0, 0, 0, 20]);
        100
    };
    label(&mut d, base, 164, "synthetic-id");
    label(&mut d, base + 4, 192, "Clouds");
    for (side, name) in ["Room", "Default"].into_iter().enumerate() {
        let m = 216 + side * 40;
        link(&mut d, base + 8 + side * 4, m);
        table(&mut d, m, &[8, 12, 0, 8]);
        label(&mut d, m + 8, m + 12, name);
    }
    link(&mut d, 28, 336);
    table(&mut d, 336, &[14, 16, 4, 8, 0, 0, 12]);
    link(&mut d, 32, 376);
    table(&mut d, 376, &[8, 8, 0, 4]);
    link(&mut d, 348, 416);
    word(&mut d, 416, 2 + u32::from(cc.is_some()));
    mapping(
        &mut d,
        0,
        2,
        [0, 0, 3, 0, 0, 0, 0, 0, 255, 255, 255, 255, 0, 2, 0, 0],
        [0., 1., 0.75, 0.25],
    );
    mapping(
        &mut d,
        1,
        9,
        [0, 0, 3, 0, 3, 0, 0, 0, 255, 255, 255, 255, 0, 5, 0, 0],
        [0., 1., 0., 0.625],
    );
    if let Some(n) = cc {
        mapping(
            &mut d,
            2,
            10,
            [0, 0, n, 176, n, 0, 0, 0, 0, 0, 255, 240, 1, 2, 0, 0],
            [0., 127., 0.125, 0.875],
        );
    }
    let alg = json!({"algorithm_name":"Room","product_id":"com.eventide.h9.room","version":"3",
        "mmix":14.0,"dcay":3.0,"diff":10.0,"ermx":5.0,"pdly":7.0,"mod_":0,"hifq":1350,
        "size":26,"lolv":2,"hilv":7,"dcay_hot_switch":0.625,"diff_start_exp":0.75,"diff_end_exp":0.25,
        "extra_text":"private-field"});
    let mut payload = STANDARD.encode(alg.to_string());
    payload.push('\0');
    label(&mut d, 340, 940, &payload);
    d
}
fn patch(data: &[u8]) -> Value {
    Rig::inspect(None, Some(data)).unwrap().h90_patch().unwrap()
}

#[test]
fn both_mapping_sources_must_agree_before_a_saved_assignment_is_observed() {
    let data = example(false, Some(15));
    let p = patch(&data);
    assert!(!p.to_string().contains("synthetic-id"));
    assert!(!p.to_string().contains("private-field"));
    assert_eq!(p["editable"], false);
    assert_eq!(p["h90"]["routing"]["value"], "series");
    assert_eq!(p["h90"]["controls"]["A.mmix"]["status"], "editable");
    let a = &p["h90"]["assignments"];
    assert_eq!(a["A.mmix.midi_cc"]["cc"], 15);
    assert_eq!(a["A.mmix.midi_cc"]["editable"], false);
    assert_eq!(a["A.dcay.hot_switch"]["hot_switch"], 2);
    assert_eq!(a["A.diff.expression"]["raw_endpoints"], json!([0.75, 0.25]));
    assert_eq!(p["coverage"]["observed_assignments"], 3);
    assert_eq!(p["coverage"]["editable_assignments"], 0);
    assert_eq!(p["coverage"]["unresolved"].as_array().unwrap().len(), 5);
    assert!(Recipe::parse(&serde_json::to_vec(&p).unwrap()).is_err());
    let rig = Rig::inspect(None, Some(&data)).unwrap();
    let plan = Recipe::draft(&rig).unwrap().plan(&rig).unwrap();
    assert_eq!(plan.unchanged, 10);
    assert_eq!(plan.h90_coverage.unwrap()["complete_program"], false);
    for (pos, key) in [
        (464 + 40, "A.diff.expression"),
        (560 + 40, "A.dcay.hot_switch"),
        (656 + 16, "A.mmix.midi_cc"),
        (656 + 15, "A.mmix.midi_cc"),
    ] {
        let mut changed = data.clone();
        changed[pos] ^= 1;
        let report = patch(&changed);
        assert_eq!(report["h90"]["assignments"][key]["status"], "unresolved");
        assert!(report["h90"]["assignments"][key]["cc"].is_null());
        assert!(
            !report["coverage"]["unresolved"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
}

#[test]
fn absent_mix_requires_a_readable_complete_vector() {
    let data = example(true, None);
    let p = patch(&data);
    assert_eq!(p["h90"]["routing"]["value"], "parallel");
    assert_eq!(
        p["h90"]["assignments"]["A.mmix.midi_cc"]["status"],
        "absent"
    );
    for (pos, x) in [
        (348, 0),
        (416, u32::MAX),
        (424, 40),
        (464 + 40, f32::NAN.to_bits()),
        (416, 1),
    ] {
        let mut bad = data.clone();
        word(&mut bad, pos, x);
        let p = patch(&bad);
        assert_eq!(
            p["h90"]["assignments"]["A.mmix.midi_cc"]["status"],
            "unresolved"
        );
        assert_eq!(p["h90"]["assignment_tables"]["A"]["status"], "unresolved");
    }
    let mut unknown = data.clone();
    unknown[103] = 2;
    assert_eq!(patch(&unknown)["h90"]["routing"]["status"], "unresolved");
}

fn full_tables() -> Vec<u8> {
    let mut d = example(false, None);
    d.resize(5680, 0);
    link(&mut d, 24, 1824);
    table(&mut d, 1824, &[10, 16, 4, 8, 12]);
    for (owner, v) in [(1828, 1856), (344, 3152), (380, 3600)] {
        link(&mut d, owner, v);
        let program = owner == 1828;
        let ids: Vec<u32> = if program {
            (0..=28).filter(|i| !matches!(i, 4..=6 | 18)).collect()
        } else {
            (0..7).collect()
        };
        word(&mut d, v, ids.len() as u32);
        for (i, id) in ids.into_iter().enumerate() {
            let p = v + 128 + i * 44;
            link(&mut d, v + 4 + 4 * i, p);
            table(&mut d, p, &[10, 16, 8, 7, 12]);
            word(&mut d, p + 8, id);
            let float = if program {
                matches!(id,0..=2|7..=12|15..=17|23)
            } else {
                matches!(id, 0 | 1 | 5)
            };
            d[p + 7] = if float { 1 } else { 3 };
            link(&mut d, p + 12, p + 24);
            if id == 0 {
                table(&mut d, p + 24, &[6, 8, 4]);
                word(&mut d, p + 28, 0.25_f32.to_bits());
            } else {
                table(&mut d, p + 24, &[4, 4]);
            }
        }
    }
    for (from, v) in [(1832, 4144), (1836, 4768)] {
        link(&mut d, from, v);
        word(&mut d, v, 6);
        for i in 0..6 {
            let t = v + 64 + i * 84;
            link(&mut d, v + 4 + 4 * i, t);
            let obj = if from == 1832 {
                table(&mut d, t, &[12, 16, 8, 6, 7, 12]);
                d[t + 6] = 4;
                d[t + 7] = u8::from(i >= 3);
                ["alg-in-gain-obj", "alg-out-gain-obj", "alg-tails-obj"][i % 3]
            } else {
                table(&mut d, t, &[16, 16, 8, 0, 0, 6, 7, 12]);
                d[t + 6] = if i % 3 == 0 { 1 } else { 5 };
                d[t + 7] = u8::from(i % 3 == 2);
                ["activeBypassLatching-obj", "activeBypassMomentary-obj"][i / 3]
            };
            word(&mut d, t + 8, i as u32);
            label(&mut d, t + 12, t + 16, obj);
        }
    }
    d
}

#[test]
fn global_properties_and_controller_targets_fail_independently() {
    let data = full_tables();
    let doc = patch(&data);
    let g = &doc["h90"]["general"];
    assert_eq!(doc["coverage"]["unresolved"], json!([]));
    assert_eq!(g["program"]["rows"]["0"]["value"], 0.25);
    assert_eq!(g["program"]["rows"]["3"]["value"], 0);
    assert_eq!(g["B"]["rows"]["5"]["name"], "HotKnob");
    assert_eq!(
        g["targets_2"]["rows"]["5"]["object"],
        "activeBypassMomentary-obj"
    );
    for (pos, n, key) in [
        (1856, 24, "program"),
        (1984 + 28, f32::NAN.to_bits(), "program"),
        (3152 + 128 + 44 + 8, 0, "A"),
        (4144 + 64 + 8, 10, "targets_1"),
    ] {
        let mut bad = data.clone();
        word(&mut bad, pos, n);
        let report = patch(&bad);
        assert_eq!(report["h90"]["general"][key]["status"], "unresolved");
        assert_eq!(report["h90"]["general"]["B"]["status"], "observed");
        assert_eq!(report["h90"]["routing"]["status"], "observed");
    }
}

#[test]
fn native_only_routing_and_cc_changes_appear_in_inspection_and_diff() {
    let a = Rig::inspect(None, Some(&example(false, Some(0)))).unwrap();
    let b = Rig::inspect(None, Some(&example(true, Some(127)))).unwrap();
    let changes = diff::compare(&a, &b).unwrap().changes;
    assert_eq!(changes.len(), 2);
    assert_eq!(
        changes[0].path,
        "/h90/performance/assignments/A.mmix.midi_cc/cc"
    );
    assert_eq!(changes[1].path, "/h90/performance/routing/value");
    for c in changes {
        assert_eq!(json!(a).pointer(&c.path), c.before.as_ref());
        assert_eq!(json!(b).pointer(&c.path), c.after.as_ref());
    }
}
