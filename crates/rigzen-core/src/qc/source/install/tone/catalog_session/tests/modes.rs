use super::*;

mod dependent;
mod sync;

fn gated() -> Result<Catalog> {
    measure(&crate::qc::source::repository::tests::extended_catalog())
}

fn measure(repo: &[u8]) -> Result<Catalog> {
    measure_id(repo, 37, None)
}

fn measure_id(repo: &[u8], id: u32, omit: Option<usize>) -> Result<Catalog> {
    let mut cat = Catalog::from_target(repo)?;
    let trial = cat.trial_for_schema(id, 6)?;
    let settings = trial
        .probes
        .iter()
        .filter(|p| Some(p.index) != omit)
        .map(|p| {
            (
                p.key.clone(),
                json!({"index":p.index,"tested_display":p.tested_value(),
            "tested_normalized":p.target,"insertion_normalized":p.expected}),
            )
        })
        .collect();
    cat.add_observations(
        &cat.target_sha()?,
        &digest(b"synthetic"),
        [(
            id,
            Measurement {
                settings,
                ..Default::default()
            },
        )]
        .into(),
    )?;
    Ok(cat)
}

fn keys(delta: &Delta) -> Vec<&str> {
    delta
        .steps
        .iter()
        .map(|s| match s {
            Step::Edit((_, Key::Numeric(k, None)), _) => k.as_str(),
            _ => panic!("unexpected QC operation"),
        })
        .collect()
}

#[test]
fn switch_precedes_active_setting_and_follows_its_restoration() -> Result<()> {
    let cat = gated()?;
    let draft = Draft::parse(
        br#"{"format":"rigzen.tone","version":1,"name":"Test","blocks":{"R1C1":{"id":37}}}"#,
        &cat,
    )?;
    let note = draft.revise(&cat, "R1C1", "Note", None, json!("1/2"))?;
    let time = draft.revise(&cat, "R1C1", "Time (ms)", None, json!(200))?;
    let first = Binding::new(&draft, &cat, Purpose::Working)?;
    let inserted = rehearsal::inserted(&first)?;
    let defaults = first.inspect(&inserted, true)?;
    let sync = first.continuation(&note, &cat, Purpose::Working)?;
    let delta = Delta::new(&defaults, &defaults, &defaults, &sync, &inserted, None)?;
    assert_eq!(keys(&delta), vec!["Sync", "Note"]);
    let after = sync.inspect(&delta.projected, false)?;
    let accepted =
        crate::tone::Resolution::catalog("simulation", &note, &note.id()?, &delta.projected)?;
    assert!(accepted.yaml.is_some(), "{:?}", accepted.reconstruction);
    let free = sync.continuation(&time, &cat, Purpose::Working)?;
    let change = Delta::new(&after, &after, &defaults, &free, &delta.projected, None)?;
    assert_eq!(keys(&change), vec!["Note", "Sync", "Time (ms)"]);
    let mut manual = after.clone();
    manual.insert(
        (Slot::cell(0, 0), Key::Numeric("Sync".into(), None)),
        Raw::Number(0f32.to_bits()),
    );
    let next = note.revise(&cat, "R1C1", "Note", None, json!("1/8"))?;
    let next = sync.continuation(&next, &cat, Purpose::Working)?;
    assert!(Delta::new(&after, &manual, &defaults, &next, &delta.projected, None).is_err());
    let mut wrong = crate::qc::decode_binary(&delta.projected)?;
    let invalid = f32::from_bits(0.5f32.to_bits() + 1);
    wrong.chains[0].models[0].params[1]
        .param_values
        .fill(ParamValue::from_float(invalid));
    assert!(sync.inspect(&wrong.encode_to_vec(), false).is_err());
    Ok(())
}

#[test]
fn two_switch_edits_preserve_the_tested_order_and_reject_a_drifted_parent() -> Result<()> {
    let repo = crate::qc::source::repository::tests::synthetic_repo(concat!(
        r#"<?xml version="1.0" ?><Models><Category id="6" name="Test"><Model id="37" name="Two switches">"#,
        r#"<Parameter defaultValue="1" max="1" min="0" name="A Sync" stepNames="Off,On" steps="2" type="switch"/>"#,
        r#"<Parameter defaultValue="0" max="1" min="0" name="Z Mode" stepNames="Single,Dual" steps="2" type="switch"/>"#,
        r#"<Parameter defaultValue="600" max="1100" min="100" name="Time" toggleOff="0" toggleOn="1" type="float" units="ms"/>"#,
        r#"</Model></Category></Models>"#
    ));
    let mut book = measure(&repo)?;
    book.record_two_switch_starts("synthetic", vec![(37, 2, 0.5f32.to_bits())]);
    let (trial, _, _) = book.two_switch_trial(37, "Time (ms)", false)?;
    let p = &trial.probes[0];
    let mut row = Measurement::default();
    row.settings.insert(
        p.key.clone(),
        json!({"index":p.index,"tested_display":p.tested_value(),
        "tested_normalized":p.target,"insertion_normalized":p.expected}),
    );
    book.add_observations(
        &book.target_sha()?,
        &digest(b"synthetic"),
        [(37, row)].into(),
    )?;
    book.record_two_switch_reversal(37, 2, "synthetic");
    let base = Draft::parse(
        br#"{"format":"rigzen.tone","version":1,"name":"Demo","blocks":{"R1C1":{"id":37}}}"#,
        &book,
    )?;
    let edited = base.revise(&book, "R1C1", "Time (ms)", None, json!(590.))?;
    let first = Binding::new(&base, &book, Purpose::Working)?;
    let inserted = rehearsal::inserted(&first)?;
    let defaults = first.inspect(&inserted, true)?;
    let active = first.continuation(&edited, &book, Purpose::Working)?;
    let revise = Delta::new(&defaults, &defaults, &defaults, &active, &inserted, None)?;
    assert_eq!(keys(&revise), ["Z Mode", "A Sync", "Time (ms)"]);
    let after = active.inspect(&revise.projected, false)?;
    let undo = Delta::new(&after, &after, &defaults, &first, &revise.projected, None)?;
    assert_eq!(keys(&undo), ["Time (ms)", "A Sync", "Z Mode"]);
    assert_eq!(undo.projected, inserted);
    book.record_scene_trial(&book.target_sha()?, &digest(b"synthetic"), 37, 2)?;
    let scene = base.revise(&book, "R1C1", "Time (ms)", Some('A'), json!(590.))?;
    let with_scene = Binding::new(&scene, &book, Purpose::Working)?;
    let first_insert = rehearsal::inserted(&with_scene)?;
    let assignment = &with_scene.assignments[0];
    super::super::scenes::check_inserted(&with_scene, assignment, &first_insert)?;
    // The planning-only check cannot turn into a real assignment until
    // both parent reversals have been read back in their required state.
    assert!(
        super::super::scenes::assign(&with_scene, &assignment.key(None), &first_insert).is_err()
    );
    let mut drift = crate::qc::decode_binary(&first_insert)?;
    drift.chains[0].models[0].params[1]
        .param_values
        .fill(crate::qc::preset::ParamValue::from_float(1.));
    assert!(
        super::super::scenes::check_inserted(&with_scene, assignment, &drift.encode_to_vec())
            .is_err()
    );
    let initial = rehearse(&book, &scene, &scene)?;
    assert_eq!(initial["revision_requests"], 0);
    assert_eq!(initial["repeat_requests"], 0);
    let delta = Delta::new(
        &defaults,
        &defaults,
        &defaults,
        &with_scene,
        &inserted,
        None,
    )?;
    assert_eq!(delta.steps.len(), 4);
    let after = with_scene.inspect(&delta.projected, false)?;
    for mode in ["A Sync", "Z Mode"] {
        let mut manual = after.clone();
        let key = (Slot::cell(0, 0), Key::Numeric(mode.into(), None));
        manual.insert(key.clone(), defaults[&key].clone());
        assert!(
            Delta::new(
                &after,
                &manual,
                &defaults,
                &with_scene,
                &delta.projected,
                None
            )
            .is_err()
        );
    }
    Ok(())
}
