use super::*;

fn active(cat: &mut Catalog, index: usize) -> Result<()> {
    cat.record_active_pairs(&digest(b"verified-v6"), vec![(37, 0, index)]);
    cat.record_scene_trial(&cat.target_sha()?, &digest(b"synthetic"), 37, index)
}

#[test]
fn scene_dependent_rejects_missing_parent_or_missing_shared_pair() -> Result<()> {
    let mut cat = gated()?;
    let start = draft(&cat, json!({"R1C1":{"id":37}}))?;
    let scene =
        |catalog: &Catalog| start.revise(catalog, "R1C1", "Time (ms)", Some('A'), json!(300));
    assert!(scene(&cat).is_err());
    cat.record_scene_trial(&cat.target_sha()?, &digest(b"synthetic"), 37, 2)?;
    let requested = scene(&cat)?;
    assert!(Binding::new(&requested, &cat, Purpose::Working).is_err());
    cat.record_active_pairs(&digest(b"unrelated"), vec![(37, 1, 2), (38, 0, 2)]);
    assert!(Binding::new(&requested, &cat, Purpose::Working).is_err());
    assert!(cat.dependent_scene_probes(37).is_err());
    let mut no_measurement =
        Catalog::from_target(&crate::qc::source::repository::tests::extended_catalog())?;
    active(&mut no_measurement, 2)?;
    assert!(Binding::new(&requested, &no_measurement, Purpose::Working).is_err());
    assert!(no_measurement.dependent_scene_probes(37).is_err());
    Ok(())
}

#[test]
fn dependent_scene_stops_manual_parent_drift_and_keeps_the_parent_fixed() -> Result<()> {
    let mut cat = gated()?;
    active(&mut cat, 2)?;
    let start = draft(&cat, json!({"R1C1":{"id":37}}))?;
    let next = start.revise(&cat, "R1C1", "Time (ms)", Some('H'), json!(350))?;
    assert!(
        next.revise(&cat, "R1C1", "Sync", None, json!(true))
            .is_err()
    );
    assert!(
        next.revise(&cat, "R1C1", "Sync", Some('H'), json!(false))
            .is_err()
    );
    assert!(
        next.revise(&cat, "R1C1", "Note", Some('H'), json!("1/2"))
            .is_err()
    );
    let base = Binding::new(&start, &cat, Purpose::Working)?;
    let inserted = rehearsal::inserted(&base)?;
    let defaults = base.inspect(&inserted, true)?;
    let bound = base.continuation(&next, &cat, Purpose::Working)?;
    let mode = (Slot::cell(0, 0), Key::Numeric("Sync".into(), None));
    let mut drift = defaults.clone();
    drift.insert(mode.clone(), Raw::Number(1.0f32.to_bits()));
    assert!(Delta::new(&defaults, &drift, &defaults, &bound, &inserted, None).is_err());
    assert!(Delta::new(&drift, &defaults, &defaults, &bound, &inserted, None).is_err());
    let edit = Delta::new(&defaults, &defaults, &defaults, &bound, &inserted, None)?;
    assert_eq!(edit.steps.len(), 4);
    let after = bound.inspect(&edit.projected, false)?;
    assert!(after.get(&mode) == defaults.get(&mode));
    assert!(bound.continuation(&start, &cat, Purpose::Working).is_err());
    assert!(
        Delta::new(&after, &after, &defaults, &bound, &edit.projected, None)?
            .steps
            .is_empty()
    );
    // Replace the required mode tag with an expression tag carrying the
    // same zero. A default decoded as shared is insufficient.
    let mut missing = edit.projected.clone();
    let parent = compare::numeric_table(&missing, 0, 0, 37, 0, false)?;
    missing[parent.mode.unwrap().start - 1] = 8;
    assert!(bound.inspect(&missing, false).is_err());
    let mut manual = crate::qc::decode_binary(&edit.projected)?;
    manual.chains[0].models[0].params[0]
        .param_values
        .fill(ParamValue::from_float(1.));
    assert!(bound.inspect(&manual.encode_to_vec(), false).is_err());
    manual.chains[0].models[0].params[0]
        .param_values
        .fill(ParamValue::from_float(0.));
    manual.chains[0].models[0].params[0].scene_mode = true;
    assert!(bound.inspect(&manual.encode_to_vec(), false).is_err());
    Ok(())
}

#[test]
fn scene_choice_accepts_exact_labels_only_while_parent_stays_shared() -> Result<()> {
    let mut cat = measure(&crate::qc::source::repository::tests::synced_catalog())?;
    active(&mut cat, 1)?;
    let start = draft(&cat, json!({"R1C1":{"id":37}}))?;
    let scene = start.revise(&cat, "R1C1", "Note", Some('B'), json!("1/2"))?;
    assert!(
        scene
            .revise(&cat, "R1C1", "Note", Some('C'), json!(1))
            .is_err()
    );
    assert!(
        scene
            .revise(&cat, "R1C1", "Note", Some('C'), json!("1/3"))
            .is_err()
    );
    assert!(
        scene
            .revise(&cat, "R1C1", "Sync", None, json!(false))
            .is_err()
    );
    assert_eq!(
        Draft::parse(scene.yaml()?.as_bytes(), &cat)?.id()?,
        scene.id()?
    );
    let report = rehearse(&cat, &start, &scene)?;
    assert_eq!(report["revision_requests"], 4);
    assert_eq!(report["repeat_requests"], 0);
    Ok(())
}

#[test]
fn fixed_parents_must_share_one_approval_and_cannot_be_assigned_with_their_children() -> Result<()>
{
    use crate::qc::source::repository::tests::synthetic_repo;
    let xml = format!(
        r#"<?xml version="1.0" ?><Models><Category id="7" name="Synthetic"><Model id="7025" name="Test"><Parameter defaultValue="100" max="100" min="0" name="MIX" toggleOff="6" type="float" units="%"/><Parameter defaultValue="50" max="100" min="0" name="RATE" toggleOff="2" type="float" units="%"/><Parameter defaultValue="0" max="1" min="0" name="SYNC" stepNames="Off,On" steps="2" type="switch"/>{0}{0}{0}<Parameter defaultValue="0" max="1" min="0" name="OUT MODE" stepNames="Mono,Wet/Dry" steps="2" type="switch"/>{0}</Model></Category></Models>"#,
        r#"<Parameter hidden="true" name="Unused" type="float"/>"#,
    );
    let measured = |data: &str, omit, other| -> Result<Catalog> {
        let mut book = measure_id(&synthetic_repo(data), 7025, omit)?;
        book.record_active_pairs("one", vec![(7025, 2, 1)]);
        book.record_active_pairs(other, vec![(7025, 6, 0)]);
        Ok(book)
    };
    assert!(
        measured(&xml, None, "two")?
            .fixed_parent_probes(7025)
            .is_err()
    );
    for omitted in [0, 1, 2, 6] {
        assert!(
            measured(&xml, Some(omitted), "one")
                .and_then(|c| c.fixed_parent_probes(7025))
                .is_err()
        );
    }
    for changed in [
        xml.replace("OUT MODE", "MODE"),
        xml.replace("RATE", "SPEED"),
        xml.replace("Mono,Wet/Dry", "Off,On"),
        xml.replace(r#"toggleOff="6""#, r#"toggleOff="2""#),
        xml.replace(r#"toggleOff="2""#, r#"toggleOn="2""#),
        xml.replace(r#"name="Unused""#, r#"linkedSceneMode="0" name="Unused""#),
        xml.replace(r#"name="Unused""#, r#"toggleOn="1" name="Unused""#),
    ] {
        assert!(
            measured(&changed, None, "one")
                .and_then(|c| c.fixed_parent_probes(7025))
                .is_err()
        );
    }
    let mut c = measured(&xml, None, "one")?;
    let (children, approval) = c.fixed_parent_probes(7025)?;
    assert_eq!(approval, "one");
    c.record_parent_starts(
        "one",
        [((7025, 6), [(6, 0), (0, 1f32.to_bits())].into())].into(),
    );
    let mut trial = c.trial(7025)?;
    trial.probes = c.parent_switch_probes(7025, false)?.0;
    c.record_parent_scene(&c.target_sha()?, &digest(b"synthetic"), &trial)?;
    let base = draft(&c, json!({"R1C1":{"id":7025}}))?;
    assert!(
        base.revise(&c, "R1C1", "MIX (%)", Some('B'), json!(35))
            .is_err()
    );
    for p in children {
        c.record_scene_trial(&c.target_sha()?, &digest(b"synthetic"), 7025, p.index)?;
    }
    let assigned = base.revise(&c, "R1C1", "OUT MODE", Some('A'), json!("Wet/Dry"))?;
    let result = rehearse(&c, &base, &assigned)?;
    assert_eq!(result["repeat_requests"], 0);
    assert!(
        assigned
            .revise(&c, "R1C1", "MIX (%)", Some('B'), json!(35))
            .and_then(|d| Binding::new(&d, &c, Purpose::Working))
            .is_err()
    );
    let both = base
        .revise(&c, "R1C1", "MIX (%)", Some('B'), json!(35))?
        .revise(&c, "R1C1", "RATE (%)", Some('C'), json!(40))?;
    let prior = Binding::new(&base, &c, Purpose::Working)?;
    let grid = rehearsal::inserted(&prior)?;
    let defaults = prior.inspect(&grid, true)?;
    let next = prior.continuation(&both, &c, Purpose::Working)?;
    let delta = Delta::new(&defaults, &defaults, &defaults, &next, &grid, None)?;
    for i in [2, 6] {
        let mut drift = crate::qc::decode_binary(&delta.projected)?;
        drift.chains[0].models[0].params[i]
            .param_values
            .fill(ParamValue::from_float(1.));
        assert!(next.inspect(&drift.encode_to_vec(), false).is_err());
        let mut assigned = crate::qc::decode_binary(&delta.projected)?;
        assigned.chains[0].models[0].params[i].scene_mode = true;
        assert!(next.inspect(&assigned.encode_to_vec(), false).is_err());
    }
    Ok(())
}

#[test]
fn binary_children_with_a_fixed_parent_need_all_reversals_and_preserve_old_plans() -> Result<()> {
    use crate::qc::source::repository::tests::synthetic_repo;
    let unused = r#"<Parameter hidden="true" name="Unused" type="float"/>"#;
    let mut xml = r#"<?xml version="1.0" ?><Models><Category id="18" name="Synthetic"><Model id="18007" name="Test">"#.to_owned();
    for i in 0..25 {
        let (name, default, gate) = match i {
            4 => ("QUANTIZE", 0, true),
            5 => ("V1 ACTIVE", 1, true),
            9 => ("V2 ACTIVE", 1, true),
            15 => ("MIDI", 0, false),
            _ => {
                xml.push_str(unused);
                continue;
            }
        };
        let attr = if gate { r#" toggleOff="15""# } else { "" };
        xml.push_str(&format!(r#"<Parameter defaultValue="{default}" max="1" min="0" name="{name}" stepNames="Off,On" steps="2"{attr} type="switch"/>"#));
    }
    xml.push_str("</Model></Category></Models>");
    let load = |text: &str, omit, proof| -> Result<Catalog> {
        let mut c = measure_id(&synthetic_repo(text), 18007, omit)?;
        c.record_active_pairs("one", vec![(18007, 15, 4), (18007, 15, 5)]);
        c.record_active_pairs(proof, vec![(18007, 15, 9)]);
        Ok(c)
    };
    for omitted in [4, 5, 9, 15] {
        assert!(
            load(&xml, Some(omitted), "one")
                .and_then(|c| c.fixed_parent_probes(18007))
                .is_err()
        );
    }
    for drift in [
        xml.replace("QUANTIZE", "OTHER"),
        xml.replace("V1 ACTIVE", "V2 ACTIVE"),
        xml.replace("Off,On", "False,True"),
        xml.replace("toggleOff", "toggleOn"),
        xml.replace(r#"name="Unused""#, r#"linkedSceneMode="5" name="Unused""#),
        xml.replace(r#"name="Unused""#, r#"toggleOn="9" name="Unused""#),
    ] {
        assert!(
            load(&drift, None, "one")
                .and_then(|c| c.fixed_parent_probes(18007))
                .is_err()
        );
    }
    let mut c = load(&xml, None, "one")?;
    assert!(load(&xml, None, "two")?.fixed_parent_probes(18007).is_err());
    assert!(c.dependent_scene_probes(18007).is_err());
    let (probes, proof) = c.fixed_parent_probes(18007)?;
    assert_eq!(proof, "one");
    assert_eq!(
        probes.iter().map(|p| p.index).collect::<Vec<_>>(),
        [4, 5, 9]
    );
    let base = draft(&c, json!({"R1C1":{"id":18007}}))?;
    assert!(
        base.revise(&c, "R1C1", "QUANTIZE", Some('A'), json!(true))
            .is_err()
    );
    for p in probes {
        c.record_scene_trial(&c.target_sha()?, &digest(b"synthetic"), 18007, p.index)?;
    }
    let next = base
        .revise(&c, "R1C1", "QUANTIZE", Some('A'), json!(true))?
        .revise(&c, "R1C1", "V1 ACTIVE", Some('B'), json!(false))?
        .revise(&c, "R1C1", "V2 ACTIVE", Some('C'), json!(false))?;
    let result = rehearse(&c, &base, &next)?;
    assert_eq!(result["repeat_requests"], 0);
    assert!(
        next.revise(&c, "R1C1", "MIDI", None, json!(true))
            .and_then(|v| Binding::new(&v, &c, Purpose::Working))
            .is_err()
    );
    Ok(())
}
