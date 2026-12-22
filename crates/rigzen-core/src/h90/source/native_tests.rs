use super::*;
use crate::h90::builder::factory_tests::{count, setup};

const PAIR: &[u8] = br#"format: rigzen.h90.draft
version: 1
name: New pair
routing: parallel
a: {algorithm: Room, reference: 3, controls: {Mix: 21}}
b: {algorithm: Spring, reference: 2}
"#;

pub(super) fn samples() -> Result<(NativeLibrary, Ids)> {
    let (profile, dir, files) = setup()?;
    let mut ids = Ids::read(&files[2])?.0;
    ids.references[1] = profile.effect_reference("Spring").unwrap().to_owned();
    let programs = (1..=3).zip(files).collect();
    let library = Library::replay(&profile, 2, count(3), dir, programs)?;
    Ok((NativeLibrary::new(&library)?, ids))
}

#[test]
fn legacy_payloads_stay_on_the_observed_side_even_without_separate_mappings() -> Result<()> {
    let (mut lib, _) = samples()?;
    let example = &mut lib.examples.get_mut("Room").unwrap()[0];
    assert!(example.usable('A'));
    assert!(!example.usable('B'));
    example.effect.assignments.clear();
    assert!(!example.usable('B'));
    example.effect.payload = None;
    assert!(example.usable('B'));
    Ok(())
}

#[test]
fn a_controller_free_side_transfer_is_explicit_complete_and_pinned() -> Result<()> {
    use crate::h90::Buffer;
    let (mut lib, _) = samples()?;
    // Room uses registered controls. Use a complete legacy layout for this path.
    let mut examples = lib.examples.remove("Room").unwrap();
    let source = &mut examples[0].effect;
    source.code = 5964802;
    source.label = "Synthetic".into();
    source.payload = Some(serde_json::to_vec(&json!({
        "algorithm_name":"Mod Delay","product_id":"com.eventide.h9.moddelay","version":"3",
        "mmix":25.0,"dmix":10.0,"dlya":600.0,"dlyb":750.0,"fbka":10.0,"fbkb":25.0,
        "mshp":0.0,"mdpt":20.0,"mspd":10.0,"fltr":1000.0,
        "dmix_start_exp":0.25,"dmix_end_exp":0.75,"fbka_hot_switch":0.25
    }))?);
    let mut data = [0u8; 32];
    data[..16].copy_from_slice(&[0, 0, 3, 0, 0, 0, 0, 0, 255, 255, 255, 255, 0, 2, 0, 0]);
    for (i, value) in [0.0f32, 1.0, 0.25, 0.75].into_iter().enumerate() {
        data[16 + i * 4..20 + i * 4].copy_from_slice(&value.to_le_bytes());
    }
    source.assignments = vec![crate::h90::builder::Assignment {
        kind: 1,
        target: "tjknobs-knob9".into(),
        data,
    }];
    lib.examples.insert("Mod Delay".into(), examples);
    let doc = json!({"format":draft::FORMAT,"version":1,"name":"Opposite","routing":"series",
        "a":{"algorithm":"Rotary","reference":2},
        "b":{"algorithm":"Mod Delay","reference":{"without_controllers":3}}});
    let compile = |doc: &Value| lib.compile(&serde_json::to_vec(doc)?, None);
    let copy = compile(&doc)?;
    let origin = &lib.examples["Mod Delay"][0];
    assert_eq!(origin.effect.assignments.len(), 1);
    assert!(copy.program.effects[1].assignments.is_empty());
    assert_eq!(copy.report["assignment_actions"][1]["removed"], 1);
    assert_eq!(
        copy.report["controller_free_copies"],
        json!([{"algorithm":"Mod Delay","from":"A","to":"B",
        "reference":3,"removed_assignments":1,"mapping_preserved_on_copy":false,"changes_original":false}])
    );
    let pin = &copy.report["definition"]["b"]["reference"]["without_controllers"];
    assert_eq!(pin["side"], "A");
    let retained = Buffer::algorithm(copy.program.effects[1].payload.as_ref().unwrap())?;
    let mut fields = Buffer::algorithm(origin.effect.payload.as_ref().unwrap())?;
    fields.retain(|k, _| {
        !k.ends_with("_start_exp") && !k.ends_with("_end_exp") && !k.ends_with("_hot_switch")
    });
    assert_eq!(retained, fields);
    assert!(compile(&copy.report["definition"])?.program == copy.program);
    for (key, value) in [
        ("reference", json!(3)),
        ("reference", json!({"without_controllers":2})),
        ("controls", json!({"Mix":11})),
        ("assignments", json!({})),
    ] {
        let mut broken = doc.clone();
        broken["b"][key] = value;
        assert!(compile(&broken).is_err());
    }
    let mut stale = copy.report["definition"].clone();
    stale["b"]["reference"]["without_controllers"]["sha256"] = "stale".into();
    assert!(compile(&stale).is_err());
    lib.examples.get_mut("Mod Delay").unwrap()[0]
        .effect
        .assignments[0]
        .data[11] ^= 1;
    assert!(lib.compile(&serde_json::to_vec(&doc)?, None).is_err());
    Ok(())
}

#[test]
fn registered_transfer_requires_each_exact_assignment_and_its_mirrors() -> Result<()> {
    let (mut lib, _) = samples()?;
    let room = &mut lib.examples.get_mut("Room").unwrap()[0];
    let copy = room.without_controllers("Room")?;
    assert!(copy.assignments.is_empty());
    assert_eq!(room.effect.assignments.len(), 2);
    room.effect.assignments[1].data[11] ^= 1;
    assert!(room.without_controllers("Room").is_err());
    Ok(())
}

#[test]
fn private_effects_pin_the_source_and_preserve_every_other_setting() -> Result<()> {
    let (lib, ids) = samples()?;
    let summary = lib.summary(None);
    assert_eq!(summary["effects"]["Spring"]["A"], 1);
    assert_eq!(summary["effects"]["Spring"]["B"], 1);
    assert_eq!(summary["effects"]["Room"]["B"], 0);
    assert_eq!(lib.summary(Some("ROOM"))["algorithms"], 1);
    assert!(!summary.to_string().contains("private title"));
    let original = lib.compile(PAIR, None)?;
    let report = original.report();
    assert_eq!(report["definition"]["a"]["reference"]["program"], 3);
    assert_eq!(report["definition"]["b"]["reference"]["side"], "B");
    assert_eq!(report["preserved_assignments"], json!([2, 2]));
    assert_eq!(report["native_roundtrip_verified"], true);
    assert_eq!(report["eligible_for_review"], false);
    assert_eq!(report["device_writes"], 0);
    assert!(!report.to_string().contains("private title"));
    assert!(!report.to_string().contains(&ids.references[0]));
    let yaml = report["yaml"].as_str().unwrap().as_bytes();
    assert!(draft::draft(yaml, None, None, false).is_err());
    assert!(Tone::trial_candidate(yaml).is_err());
    let mut standalone = report["definition"].clone();
    standalone["format"] = json!(FORMAT);
    standalone["routing"] = json!("series");
    standalone["a"]["assignments"] = json!({"Diffusion":{"expression":[0,1]}});
    standalone.as_object_mut().unwrap().remove("b");
    assert!(Tone::parse(&serde_json::to_vec(&standalone)?).is_err());
    let edits = Adjustment::parse_list(
        br#"[
        {"at":"layout","control":"routing","value":"series"},
        {"at":"A","control":"Mix","value":45},
        {"at":"b.settings","control":"input_gain_db","value":-3.5}
    ]"#,
    )?;
    let next = lib.compile(yaml, Some(&edits))?;
    assert_eq!(next.program.routing, "series");
    let mut expected = original.program.clone();
    expected.routing = "series".into();
    expected.effects[1].properties.get_mut(&0).unwrap().scalar = PropertyValue::Float(-3.5);
    let payload = expected.effects[0].payload.as_mut().unwrap();
    let mut values: Value = serde_json::from_slice(payload)?;
    values["mmix"] = json!(45.);
    *payload = serde_json::to_vec(&values)?;
    assert!(expected == next.program);
    let repeat = lib.compile(
        next.report["yaml"].as_str().unwrap().as_bytes(),
        Some(&edits),
    )?;
    assert_eq!(repeat.report["changed"], false);
    assert_eq!(repeat.report["native_changed"], false);
    assert_eq!(repeat.report["native_sha256"], next.report["native_sha256"]);
    assert_eq!(lib.regression(Some(3))?["algorithms"], 3);
    assert!(lib.regression(Some(4)).is_err());
    let pairs = lib.pair_matrix(None)?;
    assert_eq!(
        pairs["ordered_pairs"].as_u64().unwrap(),
        pairs["position_a"].as_u64().unwrap() * pairs["position_b"].as_u64().unwrap()
    );
    assert!(pairs["ordered_pairs"].as_u64().unwrap() > 1);
    assert!(lib.pair_matrix(Some(4)).is_err());
    Ok(())
}

#[test]
fn native_bypass_preserves_each_side_and_requires_unassigned_integer_property() -> Result<()> {
    let (mut lib, _) = samples()?;
    let base = lib.compile(PAIR, None)?;
    let edits = Adjustment::parse_list(
        br#"[
        {"at":"a.settings","control":"bypass","value":true},
        {"at":"b.settings","control":"bypass","value":true}
    ]"#,
    )?;
    let next = lib.compile(PAIR, Some(&edits))?;
    let mut expected = base.program.clone();
    for effect in &mut expected.effects {
        effect.properties.get_mut(&2).unwrap().scalar = PropertyValue::Integer(1);
    }
    assert!(next.program == expected);
    let yaml = next.report["yaml"].as_str().unwrap().as_bytes();
    let repeat = lib.compile(yaml, Some(&edits))?;
    assert_eq!(repeat.report["native_changed"], false);
    assert!(repeat.program == expected);
    let mut doc = next.report["definition"].clone();
    doc["a"]["settings"]["bypass"] = json!(1);
    assert!(lib.compile(&serde_json::to_vec(&doc)?, None).is_err());
    assert!(draft::draft(br#"{"format":"rigzen.h90.draft","version":1,"name":"Test","a":{"algorithm":"Room","settings":{"bypass":true}}}"#, None, None, false).is_err());
    for issue in ["mapped", "wrong_type", "unknown", "missing"] {
        let effect = &mut lib.examples.get_mut("Room").unwrap()[0].effect;
        *effect = base.program.effects[0].clone();
        match issue {
            "mapped" => effect.assignments[0].target = "alg-bypass-obj".into(),
            "wrong_type" => {
                effect.properties.get_mut(&2).unwrap().scalar = PropertyValue::Float(0.)
            }
            "unknown" => effect.properties.get_mut(&2).unwrap().scalar = PropertyValue::Integer(2),
            _ => {
                effect.properties.remove(&2);
            }
        }
        assert_eq!(
            lib.summary(Some("Room"))["effects"]["Room"]["choices"][0]["bypass_editable"],
            false
        );
        assert!(lib.compile(yaml, None).is_err());
    }
    Ok(())
}

#[test]
fn library_rejects_swapped_or_stale_examples_and_unverified_edits() -> Result<()> {
    let (lib, _) = samples()?;
    let pinned = lib.draft(PAIR, None)?["definition"].clone();
    for (side, key, value) in [
        ("a", "reference", json!(1)),
        ("b", "reference", json!(1)),
        ("a", "controls", json!({"Mix":101})),
        (
            "a",
            "assignments",
            json!({"Mix":{"midi_cc":20,"range":[0,1]}}),
        ),
        ("b", "algorithm", json!("Room")),
        (
            "a",
            "reference",
            json!({"program":3,"side":"A","sha256":"different"}),
        ),
        ("b", "settings", json!({"kill_dry":"unknown"})),
    ] {
        let mut bad = pinned.clone();
        bad[side][key] = value;
        assert!(lib.draft(&serde_json::to_vec(&bad)?, None).is_err());
    }
    let invalid = Adjustment::parse_list(
        br#"[
        {"at":"A","control":"Mix","value":45},
        {"at":"B","control":"Tension","value":101}
    ]"#,
    )?;
    assert!(lib.compile(PAIR, Some(&invalid)).is_err());
    assert_eq!(lib.draft(PAIR, None)?["definition"], pinned);
    Ok(())
}

#[test]
fn saved_readback_permits_only_fresh_ids_with_matching_effect_references() -> Result<()> {
    let (lib, ids) = samples()?;
    let profile = lib.profile.as_ref();
    let d = lib.compile(PAIR, None)?;
    let staged = d.build_with(profile, &ids)?;
    let mut after = Ids::read(&d.program.offline()?)?.0;
    after.references = ids.references.clone();
    after.scope.clone_from(&ids.scope);
    let saved = d.build_with(profile, &after)?;
    assert_ne!(staged, saved);
    assert!(d.verify_saved(profile, &staged, &saved)? == after);
    let mut wrong = after.clone();
    wrong.references.swap(0, 1);
    assert!(d.build_with(profile, &wrong).is_err());
    let conflict = d.program.build_with(&wrong)?;
    assert!(d.verify_saved(profile, &staged, &conflict).is_err());
    assert!(d.verify_saved(profile, &conflict, &conflict).is_err());
    let mut wrong = after.clone();
    wrong.sides[0].clone_from(&after.program);
    assert!(d.build_with(profile, &wrong).is_err());
    let mut wrong = after.clone();
    wrong.scope.clone_from(&ids.program);
    assert!(d.build_with(profile, &wrong).is_err());
    let mut changed = d.program.clone();
    changed.routing = "series".into();
    assert!(
        d.verify_saved(profile, &staged, &changed.build_with(&after)?)
            .is_err()
    );
    let mut changed = d.program.clone();
    changed.effects[0].assignments.reverse();
    assert!(
        d.verify_saved(profile, &staged, &changed.build_with(&after)?)
            .is_err()
    );
    let mut changed = saved;
    changed.push(0);
    assert!(d.verify_saved(profile, &staged, &changed).is_err());
    Ok(())
}
