use super::*;
use crate::qc::source::repository::tests::{SYNC_XML, synthetic_repo};

fn paired(xml: &str, active: &str, inactive: &str) -> Result<Catalog> {
    let mut book = measure_id(&synthetic_repo(xml), 6001, None)?;
    book.record_active_pairs(active, vec![(6001, 0, 2)]);
    book.record_activated_pairs(inactive, vec![(6001, 0, 1)]);
    Ok(book)
}

#[test]
fn sync_foreign_child_or_extra_dependency_is_ineligible() -> Result<()> {
    for index in 0..3 {
        let mut partial = measure_id(&synthetic_repo(SYNC_XML), 6001, Some(index))?;
        partial.record_active_pairs("same", vec![(6001, 0, 2)]);
        partial.record_activated_pairs("same", vec![(6001, 0, 1)]);
        assert!(partial.sync_scene_probes(6001).is_err());
    }
    let mut missing = measure_id(&synthetic_repo(SYNC_XML), 6001, None)?;
    assert!(missing.sync_scene_probes(6001).is_err());
    missing.record_active_pairs("same", vec![(6001, 0, 2)]);
    assert!(missing.sync_scene_probes(6001).is_err());
    missing.record_activated_pairs("same", vec![(6001, 3, 1), (6002, 0, 1)]);
    assert!(missing.sync_scene_probes(6001).is_err());
    assert!(
        paired(SYNC_XML, "first", "foreign")?
            .sync_scene_probes(6001)
            .is_err()
    );
    assert!(
        paired(SYNC_XML, "same", "same")?
            .sync_scene_probes(6001)
            .is_ok()
    );
    for (from, to) in [
        (r#"name="Unused""#, r#"name="Unused" toggleOff="0""#),
        (r#"name="Unused""#, r#"name="Unused" toggleOn="2""#),
        (r#"name="Unused""#, r#"name="Unused" linkedSceneMode="0""#),
        (r#"toggleOff="0""#, r#"toggleOff="0,3""#),
        ("DELAY TIME", "DUAL TIME"),
        ("1/4", "1/4DT"),
        ("SYNC NOTE", "COLOR"),
    ] {
        let changed = SYNC_XML.replace(from, to);
        assert!(
            paired(&changed, "same", "same")
                .and_then(|book| book.sync_scene_probes(6001))
                .is_err(),
            "{from} -> {to}"
        );
    }
    Ok(())
}

#[test]
fn sync_scene_keeps_note_and_time_shared_and_requires_explicit_proof() -> Result<()> {
    let mut book = paired(SYNC_XML, "same", "same")?;
    let start = draft(&book, json!({"R1C1":{"id":6001}}))?;
    let assign = |cat: &Catalog| start.revise(cat, "R1C1", "SYNC", Some('A'), json!(true));
    assert!(assign(&book).is_err());
    let mut trial = book.trial(6001)?;
    trial.probes = book.sync_scene_probes(6001)?.0;
    assert!(
        book.record_sync_scene(&book.target_sha()?, &digest(b"other"), &trial)
            .is_err()
    );
    book.record_sync_scene(&book.target_sha()?, &digest(b"synthetic"), &trial)?;
    let next = assign(&book)?;
    let mut alternate = paired(SYNC_XML, "same", "same")?;
    assert!(Binding::new(&next, &alternate, Purpose::Working).is_err());
    alternate.record_scene_trial(&alternate.target_sha()?, &digest(b"synthetic"), 6001, 0)?;
    assert!(Binding::new(&next, &alternate, Purpose::Working).is_err());
    for (key, value) in [("SYNC NOTE", json!("1/2")), ("DELAY TIME (ms)", json!(320))] {
        for scope in [None, Some('A')] {
            assert!(
                next.revise(&book, "R1C1", key, scope, value.clone())
                    .and_then(|x| Binding::new(&x, &book, Purpose::Working))
                    .is_err()
            );
        }
    }
    let base = Binding::new(&start, &book, Purpose::Working)?;
    let inserted = rehearsal::inserted(&base)?;
    let defaults = base.inspect(&inserted, true)?;
    let bound = base.continuation(&next, &book, Purpose::Working)?;
    let delta = Delta::new(&defaults, &defaults, &defaults, &bound, &inserted, None)?;
    assert_eq!(delta.steps.len(), 2);
    let after = bound.inspect(&delta.projected, false)?;
    assert!(
        Delta::new(&after, &after, &defaults, &bound, &delta.projected, None)?
            .steps
            .is_empty()
    );
    for key in ["SYNC", "SYNC NOTE", "DELAY TIME (ms)"] {
        let mut drift = defaults.clone();
        drift.insert(
            (Slot::cell(0, 0), Key::Numeric(key.into(), None)),
            Raw::Number(1f32.to_bits()),
        );
        assert!(Delta::new(&defaults, &drift, &defaults, &bound, &inserted, None).is_err());
        assert!(Delta::new(&drift, &drift, &defaults, &bound, &inserted, None).is_err());
    }
    for i in [1, 2] {
        let mut changed = crate::qc::decode_binary(&delta.projected)?;
        changed.chains[0].models[0].params[i]
            .param_values
            .fill(ParamValue::from_float(1.));
        assert!(bound.inspect(&changed.encode_to_vec(), false).is_err());
        let mut scene = crate::qc::decode_binary(&delta.projected)?;
        scene.chains[0].models[0].params[i].scene_mode = true;
        assert!(bound.inspect(&scene.encode_to_vec(), false).is_err());
    }
    // Existing child scenes remain available with their fixed shared parent.
    book.record_scene_trial(&book.target_sha()?, &digest(b"synthetic"), 6001, 2)?;
    let time = start.revise(&book, "R1C1", "DELAY TIME (ms)", Some('A'), json!(220))?;
    assert!(Binding::new(&time, &book, Purpose::Working).is_ok());
    assert!(
        time.revise(&book, "R1C1", "SYNC", Some('A'), json!(true))
            .and_then(|x| Binding::new(&x, &book, Purpose::Working))
            .is_err()
    );
    Ok(())
}

#[test]
fn sync_group_requires_unchanged_shared_timing_through_assignment_and_repeat() -> Result<()> {
    let xml = concat!(
        r#"<?xml version="1.0" ?><Models><Category id="7" name="Synthetic"><Model id="7006" name="Test">"#,
        r#"<Parameter hidden="true" name="Unused" type="float"/>"#,
        r#"<Parameter defaultValue="5" max="10" min="0" name="SPEED" toggleOff="4" type="float" units="Hz"/>"#,
        r#"<Parameter hidden="true" name="Unused" type="float"/>"#,
        r#"<Parameter hidden="true" name="Unused" type="float"/>"#,
        r#"<Parameter defaultValue="0" max="1" min="0" name="SYNC" stepNames="Off,On" steps="2" type="switch"/>"#,
        r#"<Parameter hidden="true" name="SYNC NOTE" toggleOn="4" type="rotarySwitch"/>"#,
        "</Model></Category></Models>"
    );
    let mut book = measure_id(&synthetic_repo(xml), 7006, None)?;
    let pins = [(1, 0.5f32.to_bits()), (4, 0), (5, 0.25f32.to_bits())];
    let grant = |book: &mut Catalog| -> Result<()> {
        book.record_sync_starts("proof", [(7006, pins.into())].into());
        let mut trial = book.trial(7006)?;
        trial.probes = book.sync_group_probes(7006)?.0;
        book.record_sync_group(&book.target_sha()?, &digest(b"synthetic"), &trial)
    };
    for changed in [
        xml.replace("SPEED", "RATE"),
        xml.replace(r#"name="Unused""#, r#"name="Unused" toggleOn="4""#),
        xml.replace(r#"toggleOn="4""#, r#"toggleOn="4,1""#),
        xml.replace(
            r#"name="SYNC NOTE""#,
            r#"linkedSceneMode="4" name="SYNC NOTE""#,
        ),
    ] {
        assert!(
            measure_id(&synthetic_repo(&changed), 7006, None)
                .and_then(|mut book| grant(&mut book))
                .is_err()
        );
    }
    grant(&mut book)?;
    let base = draft(&book, json!({"R1C1":{"id":7006}}))?;
    let next = base.revise(&book, "R1C1", "SYNC", Some('A'), json!(true))?;
    let speed = "SPEED (Hz)";
    let change = base.revise(&book, "R1C1", speed, None, json!(4))?;
    assert!(Binding::new(&change, &book, Purpose::Working).is_ok());
    assert!(
        next.revise(&book, "R1C1", speed, None, json!(4))
            .and_then(|d| Binding::new(&d, &book, Purpose::Working))
            .is_err()
    );
    let placed = Binding::new(&base, &book, Purpose::Working)?;
    let insertion = rehearsal::inserted(&placed)?;
    let defaults = placed.inspect(&insertion, true)?;
    let assigned = placed.continuation(&next, &book, Purpose::Working)?;
    let delta = Delta::new(&defaults, &defaults, &defaults, &assigned, &insertion, None)?;
    assert_eq!(delta.steps.len(), 2);
    let after = assigned.inspect(&delta.projected, false)?;
    assert!(
        Delta::new(&after, &after, &defaults, &assigned, &delta.projected, None)?
            .steps
            .is_empty()
    );
    for index in [1, 5] {
        let mut grid = crate::qc::decode_binary(&delta.projected)?;
        grid.chains[0].models[0].params[index]
            .param_values
            .fill(ParamValue::from_float(0.9));
        assert!(assigned.inspect(&grid.encode_to_vec(), false).is_err());
        let mut grid = crate::qc::decode_binary(&insertion)?;
        grid.chains[0].models[0].params[index].scene_mode = true;
        // Insertion inspection reads scalar settings. The assignment
        // projection must also reject a read-only companion in scene mode.
        assert!(
            crate::tone::catalog_session::scenes::check_inserted(
                &assigned,
                &assigned.assignments[0],
                &grid.encode_to_vec()
            )
            .is_err()
        );
        assert!(
            Delta::new(
                &defaults,
                &defaults,
                &defaults,
                &assigned,
                &grid.encode_to_vec(),
                None
            )
            .is_err()
        );
    }
    for name in ["SYNC", speed] {
        let mut drift = defaults.clone();
        drift.insert(
            (Slot::cell(0, 0), Key::Numeric(name.into(), None)),
            Raw::Number(1f32.to_bits()),
        );
        assert!(Delta::new(&defaults, &drift, &defaults, &assigned, &insertion, None).is_err());
        assert!(Delta::new(&drift, &drift, &defaults, &assigned, &insertion, None).is_err());
    }
    Ok(())
}

#[test]
fn parent_switch_scene_keeps_children_shared_even_through_untouched_revisions() -> Result<()> {
    let xml = format!(
        r#"<?xml version="1.0" ?><Models><Category id="1" name="Synthetic"><Model id="1136" name="Test">{0}<Parameter defaultValue="0" max="1" min="0" name="MIDCUT" stepNames="OFF,ON" steps="2" type="switch"/><Parameter defaultValue="5" max="10" min="0" name="LEVEL" toggleOn="4" type="float" units="dB"/><Parameter defaultValue="5" max="10" min="0" name="INTENSITY" toggleOn="4" type="float" units="dB"/>{0}</Model></Category></Models>"#,
        r#"<Parameter hidden="true" name="Unused" type="float"/>"#.repeat(4)
    );
    let grant = |book: &mut Catalog| -> Result<()> {
        let starts = [(4, 0), (5, 0.5f32.to_bits()), (6, 0.5f32.to_bits())];
        book.record_parent_starts("proof", [((1136, 4), starts.into())].into());
        let mut trial = book.trial(1136)?;
        trial.probes = book.parent_switch_probes(1136, false)?.0;
        book.record_parent_scene(&book.target_sha()?, &digest(b"synthetic"), &trial)
    };
    for variant in [
        xml.replace("MIDCUT", "OTHER"),
        xml.replace("INTENSITY", "LEVEL"),
        xml.replace("OFF,ON", "HIGH,LOW"),
        xml.replace(r#"toggleOn="4""#, r#"toggleOn="4,0""#),
        xml.replace(r#"toggleOn="4""#, r#"toggleOff="4""#),
        xml.replace(r#"name="Unused""#, r#"name="Unused" toggleOn="4""#),
        xml.replace(r#"name="Unused""#, r#"name="Unused" toggleOn="5""#),
        xml.replace(r#"name="Unused""#, r#"name="Unused" linkedSceneMode="6""#),
    ] {
        assert!(
            measure_id(&synthetic_repo(&variant), 1136, None)
                .and_then(|mut c| grant(&mut c))
                .is_err()
        );
    }
    let mut c = measure_id(&synthetic_repo(&xml), 1136, None)?;
    grant(&mut c)?;
    // Another field can carry the same native name. Existing v23
    // approvals and companion guards must keep the disambiguated key.
    let duplicate = xml.replacen("Unused", "MIDCUT", 1);
    let mut named = measure_id(&synthetic_repo(&duplicate), 1136, None)?;
    grant(&mut named)?;
    let scope = named.session_controls(&named.trial(1136)?)?;
    assert!(scope.preserved_children("MIDCUT").is_none());
    assert_eq!(scope.preserved_children("MIDCUT [4]").unwrap().len(), 2);
    let original = draft(&named, json!({"R1C1":{"id":1136}}))?;
    let updated = original.revise(&named, "R1C1", "MIDCUT [4]", Some('A'), json!(true))?;
    assert_eq!(rehearse(&named, &original, &updated)?["repeat_requests"], 0);
    let d = draft(&c, json!({"R1C1":{"id":1136}}))?;
    let revised = d.revise(&c, "R1C1", "MIDCUT", Some('A'), json!(true))?;
    let prior = Binding::new(&d, &c, Purpose::Working)?;
    let grid = rehearsal::inserted(&prior)?;
    let defaults = prior.inspect(&grid, true)?;
    let assigned = prior.continuation(&revised, &c, Purpose::Working)?;
    let delta = Delta::new(&defaults, &defaults, &defaults, &assigned, &grid, None)?;
    let after = assigned.inspect(&delta.projected, false)?;
    assert_eq!(delta.steps.len(), 2);
    assert!(
        Delta::new(&after, &after, &defaults, &assigned, &delta.projected, None)?
            .steps
            .is_empty()
    );
    for key in ["LEVEL (dB)", "INTENSITY (dB)"] {
        let shared = d.revise(&c, "R1C1", key, None, json!(6))?;
        assert!(Binding::new(&shared, &c, Purpose::Working).is_ok());
        assert!(
            revised
                .revise(&c, "R1C1", key, None, json!(6))
                .and_then(|d| Binding::new(&d, &c, Purpose::Working))
                .is_err()
        );
        let mut changed = after.clone();
        changed.insert(
            (Slot::cell(0, 0), Key::Numeric(key.into(), None)),
            Raw::Number(0.6f32.to_bits()),
        );
        assert!(
            Delta::new(
                &after,
                &changed,
                &defaults,
                &assigned,
                &delta.projected,
                None
            )
            .is_err()
        );
    }
    for index in [5, 6] {
        let mut grid = crate::qc::decode_binary(&delta.projected)?;
        grid.chains[0].models[0].params[index]
            .param_values
            .fill(ParamValue::from_float(0.6));
        assert!(assigned.inspect(&grid.encode_to_vec(), false).is_err());
        let mut grid = crate::qc::decode_binary(&delta.projected)?;
        grid.chains[0].models[0].params[index].scene_mode = true;
        assert!(assigned.inspect(&grid.encode_to_vec(), false).is_err());
    }
    Ok(())
}

#[test]
fn dual_delay_scene_requires_the_matching_parent_and_all_preserved_children() -> Result<()> {
    use super::super::super::super::{Tone, simulation};
    use crate::qc::source::repository::tests::example_xml;
    let tone = Tone::parse(
        b"format: rigzen.tone\nversion: 1\nname: Synthetic\nblocks:\n  R1C1: {id: 6012}\n",
    )?;
    let grid = simulation::placement(&tone)?.encode()?;
    let xml=example_xml(&grid,"example",false,"",false)
        .replace(r#"<Category id="1""#,r#"<Category id="6""#)
        .replace(r#"<Parameter max="1" min="0" name="SYNC L" steps="2""#,
            r#"<Parameter defaultValue="1" max="1" min="0" name="SYNC L" stepNames="Off,On" steps="2""#)
        .replace(r#"toggleOn="1" type="comboBox""#,r#"toggleOn="1" type="rotarySwitch""#)
        .replace(r#"<Parameter max="1" min="0" name="SYNC R" steps="2""#,
            r#"<Parameter defaultValue="1" max="1" min="0" name="SYNC R" stepNames="Off,On" steps="2""#)
        .replace(r#"toggleOn="6" type="comboBox""#,r#"toggleOn="6" type="rotarySwitch""#);
    let mut c = measure_id(&synthetic_repo(&xml), 6012, None)?;
    let base = draft(&c, json!({"R1C1":{"id":6012}}))?;
    let revise =
        |book: &Catalog, key: &str| base.revise(book, "R1C1", key, Some('A'), json!(false));
    assert!(revise(&c, "SYNC L").is_err());
    let hash = c.target_sha()?;
    let device = digest(b"synthetic");
    c.record_scene_trial(&hash, &device, 6012, 1)?;
    assert!(revise(&c, "SYNC L").is_err());
    let pins = [
        (1, 1f32.to_bits()),
        (2, 0.5f32.to_bits()),
        (3, 0.5f32.to_bits()),
    ];
    c.record_parent_starts("proof", [((6012, 1), pins.into())].into());
    let mut trial = c.trial(6012)?;
    trial.probes = c.parent_switch_probes(6012, false)?.0;
    c.record_parent_scene(&hash, &device, &trial)?;
    let assigned = revise(&c, "SYNC L")?;
    assert!(revise(&c, "SYNC R").is_err());
    assert!(
        assigned
            .revise(&c, "R1C1", "DELAY TIME L (ms)", None, json!(300))
            .is_err()
    );
    let result = rehearse(&c, &base, &assigned)?;
    assert_eq!(result["repeat_requests"], 0);
    // Neither an independent left assignment nor a bare receipt at the
    // right address qualifies the other side's dependent readbacks.
    c.record_scene_trial(&hash, &device, 6012, 6)?;
    assert!(revise(&c, "SYNC R").is_err());
    assert!(c.parent_switch_probes(6012, true).is_err());
    let right = [
        (6, 1f32.to_bits()),
        (7, 0.75f32.to_bits()),
        (8, 0.25f32.to_bits()),
    ];
    let grant_right = |c: &mut Catalog| -> Result<()> {
        c.record_parent_starts("proof", [((6012, 6), right.into())].into());
        let mut trial = c.trial(6012)?;
        trial.probes = c.parent_switch_probes(6012, true)?.0;
        assert_eq!(trial.probes[0].key, "SYNC R");
        c.record_parent_scene(&hash, &device, &trial)
    };
    let mut only_right = measure_id(&synthetic_repo(&xml), 6012, None)?;
    grant_right(&mut only_right)?;
    assert!(revise(&only_right, "SYNC L").is_err());
    let one = revise(&only_right, "SYNC R")?;
    let result = rehearse(&only_right, &base, &one)?;
    assert_eq!(result["revision_requests"], 2);
    assert_eq!(result["repeat_requests"], 0);
    assert!(
        one.revise(&only_right, "R1C1", "DELAY TIME R (ms)", None, json!(710))
            .is_err()
    );
    grant_right(&mut c)?;
    let both = assigned.revise(&c, "R1C1", "SYNC R", Some('A'), json!(false))?;
    let parents =
        &c.tone_models(Some(6012))?["models"][0]["catalog_session"]["scene_parent_switches"];
    assert_eq!(parents[0]["control"], "SYNC L");
    assert_eq!(parents[1]["control"], "SYNC R");
    assert_eq!(
        parents[1]["keep_shared_at_insertion"],
        json!(["SYNC NOTE R", "DELAY TIME R"])
    );
    let result = rehearse(&c, &assigned, &both)?;
    assert_eq!(result["revision_requests"], 2);
    assert_eq!(result["repeat_requests"], 0);
    let prior = Binding::new(&base, &c, Purpose::Working)?;
    let grid = rehearsal::inserted(&prior)?;
    let defaults = prior.inspect(&grid, true)?;
    let bound = prior.continuation(&both, &c, Purpose::Working)?;
    let delta = Delta::new(&defaults, &defaults, &defaults, &bound, &grid, None)?;
    assert_eq!(delta.steps.len(), 4);
    let after = bound.inspect(&delta.projected, false)?;
    assert!(
        Delta::new(&after, &after, &defaults, &bound, &delta.projected, None)?
            .steps
            .is_empty()
    );
    for index in [2, 3, 7, 8] {
        let mut drift = crate::qc::decode_binary(&delta.projected)?;
        drift.chains[0].models[0].params[index]
            .param_values
            .fill(ParamValue::from_float(0.875));
        assert!(bound.inspect(&drift.encode_to_vec(), false).is_err());
        let mut drift = crate::qc::decode_binary(&delta.projected)?;
        drift.chains[0].models[0].params[index].scene_mode = true;
        assert!(bound.inspect(&drift.encode_to_vec(), false).is_err());
    }
    Ok(())
}
