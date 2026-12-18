use super::super::*;
use crate::qc::source::repository::tests::scene_switch_catalog;

fn measured_switches() -> Result<Catalog> {
    let mut catalog = Catalog::from_target(&scene_switch_catalog())?;
    let mut observations = BTreeMap::new();
    for model in [1028, 1181, 1183] {
        let trial = catalog.trial_for_schema(model, 6)?;
        let settings = trial
            .probes
            .into_iter()
            .map(|p| {
                (
                    p.key.clone(),
                    json!({"index":p.index,"tested_display":p.tested_value(),
                "tested_normalized":p.target,"insertion_normalized":p.expected}),
                )
            })
            .collect();
        observations.insert(
            model,
            Measurement {
                settings,
                ..Default::default()
            },
        );
    }
    catalog.add_observations(
        &catalog.target_sha()?,
        &digest(b"synthetic switch QC"),
        observations,
    )?;
    Ok(catalog)
}

#[test]
fn only_measured_switches_with_assignment_and_value_readbacks_can_be_scoped() -> Result<()> {
    let untested = Catalog::from_target(&scene_switch_catalog())?;
    let c = measured_switches()?;
    for (id, key, value, shared) in [(1028, "FAT", true, "C45"), (1183, "BRIGHT", false, "MID")] {
        let row = json!({"R1C1":{"id":id}});
        let base = draft(&c, row)?;
        let sound = base.revise(&c, "R1C1", key, Some('B'), json!(value))?;
        assert_eq!(
            Draft::parse(sound.yaml()?.as_bytes(), &c)?.id()?,
            sound.id()?
        );
        assert!(Binding::new(&sound, &untested, Purpose::Working).is_err());
        assert!(rehearse(&untested, &base, &sound).is_err());
        assert_eq!(
            untested.tone_models(Some(id))?["models"][0]["catalog_session"]["scene_switches"],
            0
        );
        let detail = c.tone_models(Some(id))?;
        let scope = &detail["models"][0]["catalog_session"];
        assert_eq!(scope["scene_switch_keys"], json!([key]));
        assert_eq!(scope["scene_switches"], 1);
        assert!(
            !scope["scene_numeric_keys"]
                .as_array()
                .unwrap()
                .contains(&json!(key))
        );
        assert!(base.revise(&c, "R1C1", key, Some('B'), json!(1)).is_err());
        assert!(
            base.revise(&c, "R1C1", shared, Some('B'), json!(true))
                .is_err()
        );
        let copy = sound.revise(&c, "scenes", "copy", Some('H'), json!("B"))?;
        let report = rehearse(&c, &sound, &copy)?;
        assert_eq!(report["initial_requests"], 4);
        assert_eq!(report["revision_requests"], 3);
        assert_eq!(report["repeat_requests"], 0);
        let inherited = copy.revise(&c, "scenes", "copy", Some('H'), json!("A"))?;
        assert_eq!(inherited.id()?, sound.id()?);
        assert_eq!(rehearse(&c, &copy, &inherited)?["revision_requests"], 3);
        let empty = sound.revise(&c, "scenes", "copy", Some('B'), json!("A"))?;
        assert_eq!(empty.doc.blocks["R1C1"].controls[key], json!({}));
        assert!(Binding::new(&empty, &untested, Purpose::Working).is_err());
        assert_eq!(rehearse(&c, &sound, &empty)?["revision_requests"], 3);
    }
    let unsupported = draft(&c, json!({"R1C1":{"id":1181}}))?;
    let shared = unsupported.revise(&c, "R1C1", "BRIGHT", None, json!(false))?;
    assert_eq!(rehearse(&c, &unsupported, &shared)?["revision_requests"], 1);
    let scoped = unsupported.revise(&c, "R1C1", "BRIGHT", Some('B'), json!(false))?;
    assert!(rehearse(&c, &unsupported, &scoped).is_err());
    assert!(
        scoped
            .revise(&c, "scenes", "copy", Some('B'), json!("A"))
            .is_err()
    );
    assert!(
        draft(
            &c,
            json!({"R1C1":{"id":1183,"controls":{"INPUT":{"B":true}}}})
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn switch_readback_is_exact_and_manual_edits_survive_a_different_scene() -> Result<()> {
    let c = measured_switches()?;
    let start = draft(
        &c,
        json!({"R1C1":{"id":1028,"controls":{
            "FAT":{"B":true}, "GAIN":{"B":6}
        }}}),
    )?;
    let bound = Binding::new(&start, &c, Purpose::Working)?;
    let inserted = rehearsal::inserted(&bound)?;
    let defaults = bound.inspect(&inserted, true)?;
    let first = Delta::new(&defaults, &defaults, &defaults, &bound, &inserted, Some(&c))?;
    let switch = first.review["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["control"] == "FAT")
        .context("missing QC switch")?;
    assert_eq!(switch["scene"], "B");
    assert_eq!(switch["before"], false);
    assert_eq!(switch["after"], true);

    // Derive the native expectation independently, including the seven
    // inherited leaves and every other control of the inserted amp.
    let mut expected = Preset::decode(inserted.as_slice())?;
    let params = &mut expected.chains[0].models[0].params;
    for (index, value) in [(0, 1.), (2, 0.6)] {
        params[index].scene_mode = true;
        params[index].param_values[1] = ParamValue::from_float(value);
    }
    assert_eq!(first.projected, expected.encode_to_vec());
    for invalid in [
        -0.0,
        f32::from_bits(1),
        0.5,
        f32::from_bits(1f32.to_bits() - 1),
    ] {
        expected.chains[0].models[0].params[0].param_values[7] = ParamValue::from_float(invalid);
        assert!(
            Delta::observed(
                &bound,
                &first.result,
                &first.projected,
                &expected.encode_to_vec()
            )
            .is_err()
        );
    }

    // The player turns on FAT in H. Revising C must leave H untouched.
    expected.chains[0].models[0].params[0].param_values[7] = ParamValue::from_float(1.);
    let manual = expected.encode_to_vec();
    let actual = Delta::observed(&bound, &first.result, &first.projected, &manual)?;
    let next = start.revise(&c, "R1C1", "FAT", Some('C'), json!(true))?;
    let revised = bound.continuation(&next, &c, Purpose::Working)?;
    let update = Delta::new(
        &first.result,
        &actual,
        &defaults,
        &revised,
        &manual,
        Some(&c),
    )?;
    assert_eq!(update.review["request_count"], 3);
    assert_eq!(update.review["scene_assignments"], json!([]));
    assert_eq!(update.review["changes"][0]["scene"], "C");
    assert_eq!(update.review["pending_manual_changes"][0]["scene"], "H");
    let yaml = update.review["manual_revision"]["yaml"]
        .as_str()
        .context("missing adoption")?;
    let adopted = Draft::parse(yaml.as_bytes(), &c)?;
    assert_eq!(
        adopted.doc.blocks["R1C1"].controls["FAT"],
        json!({"B":true,"C":true,"H":true})
    );
    let keep = revised.continuation(&adopted, &c, Purpose::Working)?;
    let repeat = Delta::new(
        &revised.requested(&defaults),
        &update.result,
        &defaults,
        &keep,
        &update.projected,
        Some(&c),
    )?;
    assert_eq!(repeat.review["request_count"], 0);
    assert_eq!(repeat.review["pending_manual_changes"], json!([]));
    assert_eq!(repeat.projected, update.projected);

    // A simultaneous conflicting gain change blocks the entire revision.
    expected.chains[0].models[0].params[2].param_values[1] = ParamValue::from_float(0.9);
    let changed = expected.encode_to_vec();
    let actual = Delta::observed(&bound, &first.result, &first.projected, &changed)?;
    let collision = next.revise(&c, "R1C1", "GAIN", Some('B'), json!(7))?;
    let blocked = bound.continuation(&collision, &c, Purpose::Working)?;
    let conflict = Delta::new(
        &first.result,
        &actual,
        &defaults,
        &blocked,
        &changed,
        Some(&c),
    )?;
    assert_eq!(conflict.review["can_apply"], false);
    assert_eq!(conflict.review["request_count"], 0);
    assert_eq!(conflict.review["conflicts"][0]["control"], "GAIN");
    Ok(())
}
