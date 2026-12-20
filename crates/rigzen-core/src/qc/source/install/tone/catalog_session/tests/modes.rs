use super::*;

mod dependent;

fn gated() -> Result<Catalog> {
    measure(&crate::qc::source::repository::tests::extended_catalog())
}

fn measure(repo: &[u8]) -> Result<Catalog> {
    let mut cat = Catalog::from_target(repo)?;
    let trial = cat.trial_for_schema(37, 6)?;
    let settings = trial
        .probes
        .iter()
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
            37,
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
