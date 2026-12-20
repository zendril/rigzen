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
