//! Replay the exact phase boundary between structural edits and settings.
use super::*;
use wire::StructuralTest;

fn proven(kind: StructuralTest) -> Result<Catalog> {
    let mut cat = measured("device", 0.25)?;
    cat.add_structure_observation(&cat.target_sha()?, &digest(b"device"), kind)?;
    Ok(cat)
}

fn changed(cat: &Catalog, next: &Draft, after: &[u8], command: u16) -> Result<Update> {
    let manual = 0.0625;
    let before = mounted(cat, manual, 2)?;
    let make = || extension(cat, next, manual);
    let plan = make()?;
    let review = plan.review();
    assert_eq!(review["requires_structure_approval"], true);
    assert_eq!(review["placement_requests"], 1);
    assert_eq!(review["selection_requests"], 0);
    let id = review["preview_id"].as_str().unwrap().to_owned();
    assert!(make()?.authorize("stale").is_err());
    let mut permit = plan.authorize(&id)?;
    let intent = permit.record()?;
    let observe = |n| read(11 + n as u64, 7, true, if n == 0 { &before } else { after });
    permit.begin(observe(0)?)?;
    assert_eq!(permit.request(1)?.0, command);
    assert_eq!(permit.count(), 1);
    assert!(permit.accept(observe(0)?).is_err());
    permit.accept(observe(1)?)?;
    let receipt = serde_json::to_vec_pretty(&permit.completed_report()?)?;
    make()?.verify(cat, &intent, &receipt, observe, observe(2)?)
}

fn unchanged(update: Update, after: &[u8]) -> Result<Session> {
    assert_eq!(update.review()["request_count"], 0);
    update.verify(None, |_| unreachable!(), read(14, 7, true, after)?)
}

#[test]
fn move_preserves_manual_controls_and_inheritance_at_destination() -> Result<()> {
    let cat = proven(StructuralTest::Move)?;
    let next = draft(&cat, json!({"R1C2":{"id":37},"R1C3":{"id":38}}))?;
    let mut after = Preset::decode(mounted(&cat, 0.0625, 2)?.as_slice())?;
    after.chains[0].models.swap(0, 1);
    after.bypass[0].columns.swap(0, 1);
    let bytes = after.encode_to_vec();
    let update = changed(&cat, &next, &bytes, wire::catalog_structure::GRID_MOVE)?;
    let session = unchanged(update, &bytes)?;
    let report = session.status()?;
    assert_eq!(report["working"]["R1C2"]["controls"][LEVEL], -6.0);
    assert_eq!(report["insertion_defaults"]["R1C2"]["controls"][LEVEL], 0.0);
    assert_eq!(report["pending_manual_changes"][0]["at"], "R1C2");
    assert!(report["working"]["R1C1"].is_null());
    assert_eq!(session.preview_cached(&next, &cat)?["request_count"], 0);
    assert!(session.into_save(&next).is_err());
    Ok(())
}

#[test]
fn removal_drops_only_its_own_history() -> Result<()> {
    let cat = proven(StructuralTest::Remove)?;
    let next = draft(&cat, json!({"R1C1":{"id":37}}))?;
    let bytes = mounted(&cat, 0.0625, 1)?;
    let update = changed(&cat, &next, &bytes, wire::GRID)?;
    let session = unchanged(update, &bytes)?;
    let report = session.status()?;
    assert!(report["insertion_defaults"]["R1C3"].is_null());
    assert_eq!(report["working"]["R1C1"]["controls"][LEVEL], -6.0);
    assert_eq!(session.preview_cached(&next, &cat)?["request_count"], 0);
    Ok(())
}

#[test]
fn replacement_uses_its_own_verified_defaults_then_requests_its_settings() -> Result<()> {
    let cat = proven(StructuralTest::Replace)?;
    let next = draft(&cat, json!({"R1C1":{"id":37},"R1C3":{"id":37}}))?.revise(
        &cat,
        "R1C3",
        LEVEL,
        None,
        json!(-6),
    )?;
    let mut p = Preset::decode(mounted(&cat, 0.0625, 2)?.as_slice())?;
    p.chains[0].models[2] = synthetic(&cat.trial(37)?);
    let mut state = |raw| {
        p.chains[0].models[2].params[0]
            .param_values
            .fill(ParamValue::from_float(raw));
        p.encode_to_vec()
    };
    let placed = state(0.25);
    let after = state(0.0625);
    let make = || changed(&cat, &next, &placed, wire::GRID);
    let update = make()?;
    assert_eq!(update.review()["request_count"], 1);
    let id = update.review()["build_id"].as_str().unwrap().to_owned();
    let mut permit = update.authorize(&id)?;
    let intent = permit.record()?;
    let observe = |n| {
        read(
            14 + n as u64,
            7,
            true,
            if n == 0 { &placed } else { &after },
        )
    };
    permit.begin(observe(0)?)?;
    permit.accept(observe(1)?)?;
    let receipt = serde_json::to_vec_pretty(&permit.completed_report()?)?;
    let session = make()?.verify(Some((&intent, &receipt)), observe, observe(2)?)?;
    let report = session.status()?;
    assert_eq!(report["insertion_defaults"]["R1C3"]["controls"][LEVEL], 0.0);
    assert_eq!(report["pending_manual_changes"][0]["at"], "R1C1");
    assert_eq!(session.preview_cached(&next, &cat)?["request_count"], 0);
    Ok(())
}

#[test]
fn proof_scope_and_manual_edits_block_destructive_or_bundled_edits() -> Result<()> {
    let cat = proven(StructuralTest::Remove)?;
    for blocks in [
        json!({"R1C2":{"id":37},"R1C3":{"id":38}}),
        json!({"R1C1":{"id":37},"R1C3":{"id":37}}),
        json!({"R1C3":{"id":38}}),
        json!({"R1C1":{"id":38}}),
    ] {
        assert!(extension(&cat, &draft(&cat, blocks)?, 0.0625).is_err());
    }
    let next =
        draft(&cat, json!({"R1C1":{"id":37}}))?.revise(&cat, "R1C1", LEVEL, None, json!(-6))?;
    assert!(extension(&cat, &next, 0.25).is_err());
    let cat = proven(StructuralTest::Replace)?;
    let next = draft(&cat, json!({"R1C1":{"id":38},"R1C3":{"id":38}}))?;
    assert!(extension(&cat, &next, 0.0625).is_err());
    Ok(())
}
