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
