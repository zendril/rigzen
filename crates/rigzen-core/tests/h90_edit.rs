//! Synthetic effect records, including shared vtables that straddle the vector.
use base64::{Engine, engine::general_purpose::STANDARD};
use rigzen_core::h90::{
    edit::{ROOM, render},
    parse,
};
use std::collections::BTreeMap;

#[path = "support/qc.rs"]
mod qc;

#[test]
fn one_review_preserves_manual_values_and_requires_both_devices_to_pass() {
    use rigzen_core::{
        Rig, digest,
        recipe::{Recipe, Status},
        stage::{Device, Preview},
    };
    let mut original = qc::grid(0.6, 8);
    let room = example("11.0");
    let base = Rig::inspect(Some(&original), Some(&room)).unwrap();
    let mut recipe = Recipe::draft(&base).unwrap();
    recipe.qc.as_mut().unwrap().controls[7].value = 12.;
    recipe
        .h90
        .as_mut()
        .unwrap()
        .controls
        .iter_mut()
        .find(|r| r.address == "A.mmix")
        .unwrap()
        .value = 17.;
    let id = recipe.plan(&base).unwrap().plan_id;

    // Opaque bytes change the review even without any control difference.
    original.extend(qc::bytes(400, b"opaque"));
    let changed = Rig::inspect(Some(&original), Some(&room)).unwrap();
    assert!(recipe.stage(&changed, &id).is_err());
    let manual = render(&room, &set("dcay", 1.75)).unwrap();
    let rig = Rig::inspect(Some(&original), Some(&manual)).unwrap();
    let plan = recipe.plan(&rig).unwrap();
    assert!(
        plan.differences
            .iter()
            .any(|r| r.setting.address == "A.dcay" && matches!(r.status, Status::PreserveManual))
    );
    let bundle = recipe.stage(&rig, &plan.plan_id).unwrap();
    let preview = Preview::verified(&bundle.review, &plan.plan_id).unwrap();
    assert_eq!(preview.files.len(), 2);
    for (device, pair) in &bundle.files {
        assert_eq!(preview.files[device].changes, 1);
        assert_eq!(
            preview.files[device].original_sha256,
            digest(&pair.original)
        );
        assert_eq!(
            preview.files[device].candidate_sha256,
            digest(&pair.candidate)
        );
    }
    let mut expected = qc::grid(1., 8);
    expected.extend(qc::bytes(400, b"opaque"));
    assert_eq!(bundle.files[&Device::Qc].original, original);
    assert_eq!(bundle.files[&Device::Qc].candidate, expected);
    assert_eq!(bundle.files[&Device::H90].original, manual);
    assert_eq!(
        bundle.files[&Device::H90].candidate,
        render(&manual, &set("mmix", 17.)).unwrap()
    );
    let conflict = Rig::inspect(Some(&qc::grid(0.3, 8)), Some(&manual)).unwrap();
    let plan = recipe.plan(&conflict).unwrap();
    assert_eq!(plan.conflicts, 1);
    assert!(plan.staging.files.is_empty());
    assert!(recipe.stage(&conflict, &plan.plan_id).is_err());
}

#[test]
fn static_edits_require_unambiguous_copies_and_preserve_the_other_gain_block() {
    use rigzen_core::{Rig, recipe::Recipe, stage::Device};
    for (n, duplicate) in [(1, false), (8, false), (2, false), (8, true)] {
        let raw = qc::grid_with_static(0.7, 8, &vec![0.5; n], duplicate);
        let rig = Rig::inspect(Some(&raw), None).unwrap();
        let mut recipe = Recipe::focused(&rig, Some("R4C6"), None).unwrap();
        recipe.qc.as_mut().unwrap().controls[0].value = -60.;
        let plan = recipe.plan(&rig).unwrap();
        if n == 2 || duplicate {
            assert!(plan.staging.blocked.is_some());
            assert!(recipe.stage(&rig, &plan.plan_id).is_err());
        } else {
            let bundle = recipe.stage(&rig, &plan.plan_id).unwrap();
            assert_eq!(
                bundle.files[&Device::Qc].candidate,
                qc::grid_with_static(0.7, 8, &vec![0.; n], false)
            );
        }
    }
}

fn put(bytes: &mut [u8], pos: usize, value: usize) {
    bytes[pos..pos + 4].copy_from_slice(&(value as u32).to_le_bytes());
}

fn link(bytes: &mut [u8], pos: usize, target: usize) {
    put(bytes, pos, target.wrapping_sub(pos));
}

fn text(bytes: &mut [u8], pos: usize, target: usize, label: &str) {
    link(bytes, pos, target);
    put(bytes, target, label.len());
    bytes[target + 4..target + 4 + label.len()].copy_from_slice(label.as_bytes());
}

fn example(mix: &str) -> Vec<u8> {
    let raw = format!(
        r#"{{"algorithm_name":"Room","product_id":"com.eventide.h9.room","version":"3","mmix":{mix},"dcay":1.125,"pdly":14.0,"diff":0,"size":12,"ermx":0.5,"lolv":0,"hilv":0,"hifq":1300,"mod_":0,"unknown":[ 11.0000, "  keep " ]}}"#
    );
    single(&raw, "Room")
}
fn single(raw: &str, label: &str) -> Vec<u8> {
    let encoded = STANDARD.encode(raw);
    let end = 600 + encoded.len();
    let mut file = vec![0u8; end + 1976];
    let data = &mut file;
    put(data, 0, 16);
    data[4..16].copy_from_slice(&[12, 0, 20, 0, 4, 0, 8, 0, 12, 0, 16, 0]);
    put(data, 16, 12);
    link(data, 20, end + 1384);
    link(data, 24, end + 12);
    link(data, 28, 244);
    link(data, 32, 44);
    data[end + 1282..end + 1292].copy_from_slice(&[10, 0, 8, 0, 0, 0, 0, 0, 4, 0]);
    data[end + 1252..end + 1256].copy_from_slice(&[4, 0, 4, 0]);
    for block in [44, 244] {
        let payload_field = if block == 244 { 4 } else { 0 };
        data[block - 8..block].copy_from_slice(&[8, 0, 12, 0, payload_field, 0, 8, 0]);
        put(data, block, 8);
        link(data, block + 8, block + 16);
        put(data, block + 16, 7);
        for i in 0..7 {
            let prop = block + 48 + 12 * i;
            link(data, block + 20 + 4 * i, prop);
            put(data, prop, prop.wrapping_sub(end + 1282));
            link(data, prop + 4, prop + 8);
            put(data, prop + 8, (prop + 8).wrapping_sub(end + 1252));
        }
    }
    link(data, 248, 596);
    put(data, 596, encoded.len() + 1);
    data[600..end].copy_from_slice(encoded.as_bytes());
    data[end + 1370..end + 1384].copy_from_slice(&[14, 0, 24, 0, 0, 0, 8, 0, 0, 0, 16, 0, 20, 0]);
    let meta = end + 1384;
    put(data, meta, 14);
    text(data, meta + 8, end + 1552, "Sample");
    for (i, label) in [label, "Default"].into_iter().enumerate() {
        let side = end + 1432 + i * 32;
        link(data, meta + 16 + i * 4, side);
        data[side - 8..side].copy_from_slice(&[8, 0, 12, 0, 0, 0, 8, 0]);
        put(data, side, 8);
        text(data, side + 8, end + 1600 + i * 32, label);
    }
    data[end + 1700..end + 1706].copy_from_slice(b"opaque");
    file
}

fn set(key: &str, value: f64) -> BTreeMap<String, f64> {
    BTreeMap::from([(key.to_owned(), value)])
}

#[test]
fn grows_and_shrinks_without_reserializing_unrelated_fields() {
    let original = example("1.0");
    let updated = render(&original, &set("mmix", 10.12345)).unwrap();
    let expected = example(&serde_json::to_string(&f64::from(10.12345_f32)).unwrap());
    assert_eq!(updated, expected);
    assert!(updated.len() > original.len());
    assert_eq!(render(&updated, &set("mmix", 1.)).unwrap(), original);
    assert_eq!(render(&updated, &set("mmix", 10.12345)).unwrap(), updated);
}

#[test]
fn applies_all_supported_native_keys_and_rejects_wrong_ranges() {
    let original = example("42.0");
    let changes = ROOM.iter().map(|f| (f.key.to_owned(), f.max)).collect();
    let edited = render(&original, &changes).unwrap();
    let program = parse(&edited).unwrap();
    for f in ROOM {
        assert_eq!(program.algorithm_data[&'A'][f.key], f.max);
        assert!(render(&original, &set(f.key, f.max + 1.)).is_err());
        assert!(render(&original, &set(f.key, f.min - 1.)).is_err());
    }
    assert!(render(&original, &set("mmix", f64::NAN)).is_err());
    assert!(render(&original, &set("mix", 14.)).is_err());
}

#[test]
fn refuses_unrecognized_layouts() {
    let mut source = example("12.0");
    source[20] ^= 4;
    assert!(render(&source, &set("pdly", 500.)).is_err());
    let mut source = example("12.0");
    source[24] ^= 4;
    assert!(render(&source, &set("pdly", 500.)).is_err());
    let mut source = example("12.0");
    source[44 + 48] ^= 8;
    assert!(render(&source, &set("pdly", 500.)).is_err());
    let mut source = example("12.0");
    source.extend([0; 16]);
    assert!(render(&source, &set("dcay", 1.5)).is_err());
}
fn spring(decay: &str) -> String {
    format!(
        r#"{{"algorithm_name":"Spring","product_id":"com.eventide.h9.spring","version":"3","mmix":11.0,"dcay":{decay},"styp":0,"nspr":2,"tnsn":2,"mod_":0,"ldmp":5,"hdmp":5,"reso":0,"trpp":1,"tint":0,"tspd":10,"tspd_start_exp":0.123456,"unused":111.000}}"#
    )
}

// Different A and B payload sizes change the relative offsets independently.
// The expected file is always rebuilt from scratch, never spliced.
fn pair(tone: &str, decay: &str) -> Vec<u8> {
    let a_raw = format!(
        r#"{{"algorithm_name":"Rotary","product_id":"com.eventide.h9.rotary","version":"3","mmis":20.0,"tone":{tone},"type":0,"rhmx":80,"rspd":9,"hspd":7,"dmod":1,"smod":2,"mrat":0.125,"msrc":0,"tone_denormalized_pretaper":12.3456789}}"#
    );
    let encoded = STANDARD.encode(a_raw);
    let secondary = STANDARD.encode(spring(decay));
    let b_end = 372 + secondary.len();
    let a = b_end + 16;
    let a_start = a + 356;
    let end = a_start + encoded.len();
    let mut file = vec![0u8; end + 1964];
    let data = &mut file;
    put(data, 0, 16);
    data[4..16].copy_from_slice(&[12, 0, 20, 0, 4, 0, 8, 0, 12, 0, 16, 0]);
    put(data, 16, 12);
    link(data, 20, end + 1384);
    link(data, 24, end + 12);
    link(data, 28, a);
    link(data, 32, 36);
    data[end + 1282..end + 1292].copy_from_slice(&[10, 0, 8, 0, 0, 0, 0, 0, 4, 0]);
    data[end + 1252..end + 1256].copy_from_slice(&[4, 0, 4, 0]);
    data[end + 1062..end + 1066].copy_from_slice(&[4, 0, 4, 0]);
    data[a_start - 30..a_start - 20].copy_from_slice(&[10, 0, 8, 0, 0, 0, 0, 0, 4, 0]);
    data[a - 14..a].copy_from_slice(&[14, 0, 16, 0, 4, 0, 8, 0, 0, 0, 0, 0, 12, 0]);
    data[a + 90..a + 100].copy_from_slice(&[10, 0, 44, 0, 4, 0, 8, 0, 12, 0]);
    for (block, props, payload, preset) in
        [(36, 192, 372, &secondary), (a, a + 164, a_start, &encoded)]
    {
        put(data, block, block.wrapping_sub(a - 14));
        link(data, block + 4, payload - 4);
        link(data, block + 8, props);
        link(data, block + 12, block + 16);
        put(data, props, 7);
        put(data, payload - 4, preset.len() + 1);
        data[payload..payload + preset.len()].copy_from_slice(preset.as_bytes());
        for i in 0..7 {
            let prop = props + 32 + 12 * i;
            link(data, props + 4 + 4 * i, prop);
            let vt = if i == 0 { a_start - 30 } else { end + 1282 };
            let val = if i < 5 { end + 1252 } else { end + 1062 };
            put(data, prop, prop.wrapping_sub(vt));
            link(data, prop + 4, prop + 8);
            put(data, prop + 8, (prop + 8).wrapping_sub(val));
        }
    }
    for (start, first, second) in [(52, 128, 64), (a + 16, a + 100, a + 28)] {
        put(data, start, 2);
        link(data, start + 4, first);
        link(data, start + 8, second);
        for pos in [first, second] {
            put(data, pos, pos.wrapping_sub(a + 90));
            data[pos + 8..pos + 44].fill(0x53);
        }
    }
    data[end + 1370..end + 1384].copy_from_slice(&[14, 0, 24, 0, 0, 0, 8, 0, 0, 0, 16, 0, 20, 0]);
    let meta = end + 1384;
    put(data, meta, 14);
    text(data, meta + 8, end + 1552, "Sample");
    for (i, label) in ["Demo spin", "Spring"].into_iter().enumerate() {
        let side = end + 1432 + i * 32;
        link(data, meta + 16 + i * 4, side);
        put(data, side, 8);
        data[side - 8..side].copy_from_slice(&[8, 0, 12, 0, 0, 0, 8, 0]);
        text(data, side + 8, end + 1600 + i * 32, label);
    }
    data[end + 1700..end + 1706].copy_from_slice(b"opaque");
    file
}

#[test]
fn changing_both_sides_preserves_mappings_and_unrelated_numbers() {
    use rigzen_core::h90::effects::{fields, render};
    let original = pair("1.0", "1.0");
    assert_eq!(fields(&parse(&original).unwrap()).unwrap().len(), 22);
    let only_b = render(&original, &set("B.dcay", 10.125)).unwrap();
    assert_eq!(only_b, pair("1.0", "10.125"));
    let only_a = render(&original, &set("A.tone", 55.125)).unwrap();
    assert_eq!(only_a, pair("55.125", "1.0"));
    let both = BTreeMap::from([("A.tone".into(), 55.125), ("B.dcay".into(), 10.125)]);
    let updated = render(&original, &both).unwrap();
    assert_eq!(updated, pair("55.125", "10.125"));
    assert_eq!(updated, render(&updated, &both).unwrap());
    assert_eq!(updated, render(&only_b, &set("A.tone", 55.125)).unwrap());
}

#[test]
fn refuses_unverified_selectors_wrong_sides_or_bad_mapping_tables() {
    use rigzen_core::h90::effects::render;
    let mut file = pair("10.0", "1.125");
    for (key, bad) in [
        ("A.type", 0.5),
        ("A.msrc", 2.),
        ("A.mrat", 0.2),
        ("B.nspr", 1.5),
        ("B.styp", 0.3),
        ("B.trpp", 2.),
        ("B.tspd_start_exp", 0.5),
        ("A.mmix", 20.),
        ("B.mmis", 15.),
    ] {
        assert!(render(&file, &set(key, bad)).is_err());
    }
    file[64] ^= 4;
    assert!(render(&file, &set("B.mmix", 15.)).is_err());
}

#[test]
fn a_single_spring_preserves_the_other_side() {
    use rigzen_core::h90::effects::{fields, render};
    let source = single(&spring("1.125"), "Spring");
    assert_eq!(fields(&parse(&source).unwrap()).unwrap().len(), 12);
    let updated = render(&source, &set("A.dcay", 12.8125)).unwrap();
    assert_eq!(updated, single(&spring("12.8125"), "Spring"));
    assert!(render(&source, &set("B.dcay", 3.)).is_err());
}

#[test]
fn reviewed_plan_binds_source_including_opaque_bytes_and_preserves_manual_edits() {
    use rigzen_core::{Rig, recipe::Recipe};
    let original = example("7.0");
    let base = Rig::inspect(None, Some(&original)).unwrap();
    let mut recipe = Recipe::draft(&base).unwrap();
    let room = &mut recipe.h90.as_mut().unwrap().controls;
    room.iter_mut()
        .find(|s| s.address == "A.mmix")
        .unwrap()
        .value = 16.0;
    let id = recipe.plan(&base).unwrap().plan_id;
    let mut other = original.clone();
    let last = other.len() - 1;
    other[last] ^= 1;
    assert!(recipe.render_h90(&other, &id).is_err());
    let changed = render(&original, &set("dcay", 1.75)).unwrap();
    let current = Rig::inspect(None, Some(&changed)).unwrap();
    let checked = recipe.plan(&current).unwrap();
    assert!(recipe.render_h90(&changed, &id).is_err());
    let copy = recipe.render_h90(&changed, &checked.plan_id).unwrap();
    assert_eq!(copy, render(&changed, &set("mmix", 16.)).unwrap());
    let conflict = example("8.0");
    let conflict_id = recipe
        .plan(&Rig::inspect(None, Some(&conflict)).unwrap())
        .unwrap()
        .plan_id;
    assert!(recipe.render_h90(&conflict, &conflict_id).is_err());
    let done = recipe
        .plan(&Rig::inspect(None, Some(&copy)).unwrap())
        .unwrap();
    assert!(recipe.render_h90(&copy, &done.plan_id).is_err());
}

#[test]
fn recipe_validates_layout_and_selector_domain_before_rendering() {
    use rigzen_core::{
        Rig,
        recipe::{Layout, Recipe},
    };
    let original = pair("1.0", "1.0");
    let rig = Rig::inspect(None, Some(&original)).unwrap();
    let mut recipe = Recipe::draft(&rig).unwrap();
    recipe.h90.as_mut().unwrap().layout = Some(Layout::SpringV3);
    assert!(recipe.plan(&rig).is_err());
    recipe.h90.as_mut().unwrap().layout = Some(Layout::RotarySpringV3);
    recipe
        .h90
        .as_mut()
        .unwrap()
        .controls
        .iter_mut()
        .find(|s| s.address == "A.mrat")
        .unwrap()
        .value = 0.2;
    assert!(recipe.plan(&rig).is_err());
    let mut recipe = Recipe::draft(&rig).unwrap();
    for (key, value) in [("A.tone", 55.125), ("B.dcay", 10.125)] {
        recipe
            .h90
            .as_mut()
            .unwrap()
            .controls
            .iter_mut()
            .find(|s| s.address == key)
            .unwrap()
            .value = value;
    }
    let reviewed = Recipe::parse(recipe.yaml().unwrap().as_bytes()).unwrap();
    let plan = reviewed.plan(&rig).unwrap();
    assert_eq!(plan.differences.len(), 2);
    assert_eq!(
        reviewed.render_h90(&original, &plan.plan_id).unwrap(),
        pair("55.125", "10.125")
    );
}
