//! Each accepted readback is a possible stopping point. A bypass swap
//! must preserve both branches even if the next request never arrives.
use super::{structure::session, *};

fn pair(f: &Fixture, first: Value, second: Value, extra: bool) -> Result<Draft> {
    let mut blocks = json!({
        "R1C1":{"id":10}, "R3C2":{"id":10},
        "R4C2":{"id":10,"bypass":first}, "R4C3":{"id":10,"bypass":second}
    });
    if extra {
        blocks["R4C4"] = json!({"id":10});
    }
    Draft::parse(
        &serde_json::to_vec(&json!({
            "format":"rigzen.tone","version":1,"name":"Test",
            "parallel":{"split":2,"merge":6},"blocks":blocks
        }))?,
        &f.cat,
    )
}

fn verified_swap(
    f: &Fixture,
    old: &Draft,
    next: &Draft,
    disable_scene: Option<char>,
    enable_scene: Option<char>,
    visits: Value,
) -> Result<()> {
    let previous = session(f, old)?;
    let before = previous.current().working_grid();
    let bound = previous.next(next, &f.cat)?;
    let delta = previous.delta(&bound, previous.current(), Some(&f.cat))?;
    let expected = json!([
        {"at":"R4C3","scene":enable_scene,"bypass":false},
        {"at":"R4C2","scene":disable_scene,"bypass":true}
    ]);
    assert_eq!(delta.review["branch_bypass_order"], expected);
    if !visits.is_null() {
        assert_eq!(delta.review["scene_selections"], visits);
    }
    assert_eq!(delta.steps.len(), 2 + visits.as_array().map_or(0, Vec::len));

    // Even an exact update of the right flag at the wrong time is unsafe.
    let wrong = Step::Edit(
        (Slot::cell(3, 1), Key::Bypass(disable_scene)),
        Raw::Bypass(true),
    );
    let dry = wrong.project(&bound, before)?;
    assert!(bound.check_branches(&dry, false).is_err());
    assert!(wrong.compare(&bound, before, &dry).is_err());

    let mut reads = vec![('A', before.to_vec())];
    for step in delta.steps {
        let (scene, old) = reads.last().unwrap();
        assert_eq!(step.active_scene(), *scene);
        let bytes = step.project(&bound, old)?;
        bound.check_branches(&bytes, false)?;
        reads.push((step.next_scene(), bytes));
    }
    let observe = |i: usize| {
        let (scene, bytes) = &reads[i];
        let grid = f.read(4 + i as u64, 7, true, bytes)?;
        let mut report = grid.report(true)?;
        report["binding"]["active_scene"] = json!(*scene as u8 - b'A');
        report["active_scene"] = json!(*scene);
        VacantGrid::decode(
            &serde_json::to_vec_pretty(&report)?,
            bytes,
            &listing(),
            &f.target,
        )
    };
    let make = || session(f, old)?.preview(next, &f.cat, f.read(3, 7, true, before)?);
    let update = make()?;
    let id = update.review()["build_id"].as_str().unwrap().to_owned();
    let mut permit = update.authorize(&id)?;
    let record = permit.record()?;
    permit.begin(observe(0)?)?;
    for i in 1..reads.len() {
        permit.request(i as u64)?;
        permit.accept(observe(i)?)?;
    }
    let receipt = serde_json::to_vec_pretty(&permit.completed_report()?)?;
    let independent = f.read(50, 7, true, &reads.last().unwrap().1)?;
    let accepted = make()?.verify(Some((&record, &receipt)), observe, independent)?;
    assert_eq!(accepted.preview_cached(next, &f.cat)?["request_count"], 0);
    Ok(())
}

#[test]
fn enable_before_shared_or_single_scene_disable_without_extra_visits() -> Result<()> {
    let f = Fixture::new()?;
    verified_swap(
        &f,
        &pair(&f, json!(false), json!(true), false)?,
        &pair(&f, json!(true), json!(false), false)?,
        None,
        None,
        Value::Null,
    )?;
    verified_swap(
        &f,
        &pair(&f, json!({"B":false}), json!({"B":true}), false)?,
        &pair(&f, json!({"B":true}), json!({"B":false}), false)?,
        Some('B'),
        Some('B'),
        json!(["B", "A"]),
    )?;
    Ok(())
}

#[test]
fn defer_a_shared_disable_until_the_last_scene_is_enabled() -> Result<()> {
    let f = Fixture::new()?;
    verified_swap(
        &f,
        &pair(&f, json!(false), json!({"H":true}), false)?,
        &pair(&f, json!(true), json!({"H":false}), false)?,
        None,
        Some('H'),
        json!(["H", "A"]),
    )
}

#[test]
fn safe_legacy_order_is_unchanged_until_a_manual_bypass_removes_its_survivor() -> Result<()> {
    let f = Fixture::new()?;
    let old = pair(&f, json!(false), json!(true), true)?;
    let next = pair(&f, json!(true), json!(false), true)?;
    let prev = session(&f, &old)?;
    let bound = prev.next(&next, &f.cat)?;
    let safe = prev.delta(&bound, prev.current(), Some(&f.cat))?;
    assert!(safe.review.get("branch_bypass_order").is_none());
    assert!(
        matches!(safe.steps.first(),Some(Step::Edit((c,Key::Bypass(None)),Raw::Bypass(true))) if *c==Slot::cell(3,1))
    );
    let mut p = Preset::decode(prev.current().working_grid())?;
    p.bypass[3].columns[3].scenes.fill(Flag { bypass: true });
    let fresh = f.read(3, 7, true, &p.encode_to_vec())?;
    let revised = prev.delta(&bound, &fresh, Some(&f.cat))?;
    assert_eq!(revised.review["branch_bypass_order"][0]["at"], "R4C3");
    assert_eq!(revised.review["pending_manual_changes"][0]["at"], "R4C4");
    assert_ne!(safe.review["preview_id"], revised.review["preview_id"]);
    let impossible = pair(&f, json!(true), json!(true), true)?;
    assert!(prev.preview(&impossible, &f.cat, fresh).is_err());
    Ok(())
}
