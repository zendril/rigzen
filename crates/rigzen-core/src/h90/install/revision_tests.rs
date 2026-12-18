//! Synthetic working responses keep the saved program fixed throughout a
//! revision. The encoder and terminal save are checked against independent
//! expectations for the two banks, assignments and display formatting.
use super::super::tests::observation;
use super::{tests::complete_definition, *};
use crate::h90::{builder::knob_events, install::device::tests::guarded_program, tone::EXAMPLE};

const PAIR: &str = r#"format: rigzen.h90
version: 1
name: Example
a:
  algorithm: Rotary
  controls: {Mix: 24, Mod Source: Sine, Mod Rate: 0.125, Tone: 8}
  assignments: {Horn Speed: {expression: [0, 1]}}
b:
  algorithm: Spring
  controls: {Mix: 35, Low Damping: 25, Tension: 52, Tremolo Intensity: 7}
  assignments: {Tremolo Intensity: {hot_switch: 2, end: 0.5}}
"#;

fn approve<'a>(before: &'a WorkingObservation, tone: &Tone) -> Result<ParameterTrial<'a>> {
    let plan = before.tone_update(tone, None)?;
    let key = plan.review()["preview_id"]
        .as_str()
        .with_context(|| plan.review()["blockers"].to_string())?
        .to_owned();
    plan.approved(&key)?.context("expected a revision")
}

fn dispatch(edit: &mut ParameterTrial<'_>, obs: &WorkingObservation) -> Result<Vec<u8>> {
    let key = edit.review()["edit_id"].as_str().unwrap().to_owned();
    Ok(edit.authorize(&key, obs)?.into_bytes())
}

#[test]
fn a_manual_revision_is_complete_zero_write_and_bound_to_the_last_observation() -> Result<()> {
    let first = Tone::parse(PAIR.as_bytes())?;
    let original = first.yaml()?;
    let p = guarded_program(&first.definition()?)?;
    let (baseline, _) = observation(&p, None, &[])?;
    let clean = baseline.manual_changes(&first)?;
    assert_eq!(clean["pending_manual_changes"], json!([]));
    assert!(clean.get("manual_revision").is_none());
    let (actual, _) = observation(&p, Some(1), &[([0, 6, 5], 17.), ([1, 6, 0], 9.)])?;
    let held = actual.manual_changes(&first)?;
    let proposal = &held["manual_revision"];
    assert_eq!(held["pending_manual_changes"].as_array().unwrap().len(), 2);
    assert_eq!(proposal["request_count"], 0);
    assert_eq!(proposal["requires_fresh_preview"], true);
    assert_eq!(proposal["applied"], false);
    assert_eq!(proposal["approved"], false);
    assert_eq!(first.yaml()?, original);
    let accepted = Tone::parse(proposal["yaml"].as_str().unwrap().as_bytes())?;
    let expected = first
        .revise('A', "Tone", json!(17))?
        .revise('B', "Mix", json!(9))?;
    assert!(accepted == expected);
    let plan = actual.tone_update(&accepted, Some((&actual, &first)))?;
    assert_eq!(plan.review()["preserved"], json!([]));
    let id = plan.review()["preview_id"].as_str().unwrap().to_owned();
    assert!(plan.approved(&id)?.is_none());
    let (stale, _) = observation(&p, Some(1), &[([0, 6, 5], 20.), ([1, 6, 0], 9.)])?;
    let conflict = stale.tone_update(&accepted, Some((&actual, &first)))?;
    assert_eq!(conflict.review()["can_apply"], false);
    assert_eq!(conflict.review()["working_edits"], 0);
    let reverted = baseline.tone_update(&accepted, Some((&actual, &first)))?;
    assert_eq!(reverted.review()["can_apply"], false);
    assert_eq!(reverted.review()["working_edits"], 0);
    Ok(())
}

#[test]
fn manual_yaml_uses_named_choices_and_exact_short_decimals_on_both_paths() -> Result<()> {
    let first = Tone::parse(PAIR.as_bytes())?;
    let p = guarded_program(&first.definition()?)?;
    let mut rehearsal = crate::h90::tone::Rehearsal::default();
    rehearsal.apply(&first, None)?;
    rehearsal.simulate_turn('A', "Mod Source", json!("Triangle"))?;
    // Adjacent native values must stay distinguishable even when they would
    // round to the same number on a one-decimal display.
    for mix in [29.1_f32, 29.1_f32.next_up()] {
        let (actual, _) = observation(&p, Some(1), &[([0, 6, 9], 1.), ([1, 6, 0], mix)])?;
        let reported = actual.manual_changes(&first)?;
        let simulated = rehearsal.simulate_turn('B', "Mix", json!(mix))?;
        let yaml = &reported["manual_revision"]["yaml"];
        assert_eq!(yaml, &simulated["manual_revision"]["yaml"]);
        let accepted = Tone::parse(yaml.as_str().context("missing proposal")?.as_bytes())?;
        let document = serde_json::to_value(&accepted)?;
        assert_eq!(document["a"]["controls"]["Mod Source"], "Triangle");
        let shown = document["b"]["controls"]["Mix"].as_f64().unwrap();
        assert_eq!((shown as f32).to_bits(), mix.to_bits());
        if mix == 29.1_f32 {
            assert_eq!(shown, 29.1);
        }
        let plan = actual.tone_update(&accepted, Some((&actual, &first)))?;
        assert_eq!(plan.review()["working_edits"], 0);
        assert_eq!(plan.review()["preserved"], json!([]));
        assert_eq!(plan.review()["can_apply"], true);
        assert_eq!(rehearsal.preview(&accepted)?["working_edits"], 0);
    }
    Ok(())
}

#[test]
fn both_banks_one_approval_and_independent_readbacks_then_separate_save() -> Result<()> {
    let first = Tone::parse(PAIR.as_bytes())?;
    let p = guarded_program(&first.definition()?)?;
    let (before, _) = observation(&p, None, &[])?;
    let requested = PAIR
        .replace("Tone: 8", "Tone: 17")
        .replace("Mix: 35", "Mix: 9")
        .replace("Low Damping: 25", "Low Damping: 27")
        .replace("Intensity: 7", "Intensity: 11");
    let tone = Tone::parse(requested.as_bytes())?;
    let tone = Tone::parse(&serde_json::to_vec(&tone)?)?;
    let mut edit = approve(&before, &tone)?;
    let start = before.tone_start(&tone)?;
    let discovery = before.models(None)?;
    for side in ["A", "B"] {
        for row in discovery["current"]["sides"][side]["controls"]
            .as_array()
            .unwrap()
        {
            let Some(name) = row["registered_name"].as_str() else {
                continue;
            };
            let approved = &start["session_scope"]["whole_numbers"][format!("{side}.{name}")];
            assert_eq!(
                row["direct_text"]["eligible_for_preview"],
                approved.is_array(),
                "{side}.{name}"
            );
            if approved.is_array() {
                assert_eq!(row["direct_text"]["whole_numbers"], *approved);
                assert_eq!(row["direct_text"]["hardware_readback"], json!([]));
            }
        }
    }
    assert_ne!(start["preview_id"], start["start_id"]);
    assert_eq!(
        start["session_scope"]["whole_numbers"]["B.Low Damping"],
        json!([1, 99])
    );
    assert!(start["session_scope"]["whole_numbers"]["B.High Damping"].is_null());
    assert_eq!(edit.review()["edit_count"], 4);
    assert_eq!(edit.intermediate_count(), 3);
    assert_eq!(edit.review()["saves"], 0);
    let mut frame = dispatch(&mut edit, &before)?;
    assert!(dispatch(&mut edit, &before).is_err());
    let mut working = Vec::new();
    let edits = [
        ([0, 6, 5], "tone", 17),
        ([1, 6, 0], "mmix", 9),
        ([1, 6, 6], "ldmp", 27),
        ([1, 6, 10], "tint", 11),
    ];
    for (i, (at, name, value)) in edits.into_iter().enumerate() {
        // Decode the row without using the production address helper.
        let (tag, bytes) = wire::decode(&frame, &mut 512)?;
        assert_eq!(tag, 0x18);
        let b = Buffer(&bytes);
        let r = b.required(b.payload(tag)?, 0)?;
        assert_eq!(
            [
                u32::from(b.byte(r, 0)?),
                u32::from(b.byte(r, 1)?),
                b.uint(r, 2)?
            ],
            at
        );
        let property = b.tables(r, 3, 1)?[0];
        assert_eq!(b.text(b.required(property, 2)?, 0)?, value.to_string());
        let events = knob_events(&before.working.id, 99, at, name, value);
        working.push((at, f32::from(value)));
        let (current, snapshot) = observation(&p, Some(1), &working)?;
        if i < 3 {
            assert!(edit.verify(&current, &events).is_err());
            frame = edit.advance(&snapshot, &events)?.into_bytes();
            assert!(current.active_save(&before, &tone, "bound", 1).is_err());
            continue;
        }
        let verified = edit.verify(&current, &events)?;
        assert_eq!(verified["verification"]["independent_readbacks"], 4);
        assert_eq!(verified["verification"]["assignments_unchanged"], true);
        assert!(edit.advance(&snapshot, &events).is_err());
        assert_eq!(
            current
                .tone_update(&tone, Some((&before, &first)))?
                .review()["working_edits"],
            0
        );
        let save = current.active_save(&before, &tone, "bound", 1)?;
        assert_eq!(save.review()["changes"].as_array().unwrap().len(), 4);
        let (after, saved_events) = complete_definition(&current, tone.definition()?)?;
        let proof = save.verify(&after, &saved_events)?;
        assert_eq!(proof["other_slots_unchanged"], 98);
        assert_eq!(after.tone_update(&tone, None)?.review()["working_edits"], 0);
        let mut wrong = tone.definition()?;
        wrong.set_controls(&BTreeMap::from([("B.ldmp", 26.)]))?;
        let (wrong, events) = complete_definition(&current, wrong)?;
        assert!(save.verify(&wrong, &events).is_err());
    }
    Ok(())
}

#[test]
fn a_mismatched_step_stops_the_revision_without_a_second_delivery() -> Result<()> {
    let first = Tone::parse(PAIR.as_bytes())?;
    let p = guarded_program(&first.definition()?)?;
    let (before, _) = observation(&p, None, &[])?;
    let tone = Tone::parse(
        PAIR.replace("Tone: 8", "Tone: 9")
            .replace("Mix: 35", "Mix: 40")
            .as_bytes(),
    )?;
    let at = [0, 6, 5];
    let changes = [(at, 9.)];
    let (_, correct) = observation(&p, Some(1), &changes)?;
    let (_, collateral) = observation(&p, Some(1), &[(at, 9.), ([1, 6, 0], 40.)])?;
    let (_, other) = observation(&p, Some(1), &[(at, 9.), ([1, 6, 2], 50.)])?;
    let ok = knob_events(&before.working.id, 99, at, "tone", 9);
    for (snap, events) in [
        (&collateral, ok.clone()),
        (&other, ok.clone()),
        (
            &correct,
            knob_events(&before.working.id, 99, [1, 6, 5], "tone", 9),
        ),
        (
            &correct,
            knob_events(&before.working.id, 99, at, "tone", 10),
        ),
        (&correct, Vec::new()),
    ] {
        let mut edit = approve(&before, &tone)?;
        assert!(edit.advance(&correct, &ok).is_err());
        dispatch(&mut edit, &before)?;
        assert!(edit.advance(snap, &events).is_err());
        assert!(edit.advance(&correct, &ok).is_err());
        assert!(dispatch(&mut edit, &before).is_err());
    }
    Ok(())
}

#[test]
fn fractional_sources_manual_edits_and_unverified_addresses_stay_protected() -> Result<()> {
    let initial = Tone::parse(EXAMPLE.as_bytes())?;
    let p = guarded_program(&initial.definition()?)?;
    let (mut before, _) = observation(&p, None, &[])?;
    let revision = |controls: &str| {
        Tone::parse(
            crate::h90::tone::WORKING
                .replace("Mix: 24", controls)
                .as_bytes(),
        )
    };
    for (request, reason) in [
        ("Mix: 25, Diffusion: 8", "requires_reversible_whole_number"),
        ("Size: 0", "requires_reversible_whole_number"),
        ("Size: 33.25", "requires_reversible_whole_number"),
        ("Mix: 26, Decay: 2", "unsupported_working_control"),
    ] {
        let patch = revision(request)?;
        let update = before.tone_update(&patch, None)?;
        assert_eq!(update.review()["blockers"][0]["reason"], reason);
        assert_eq!(update.review()["working_edits"], 0);
        assert!(update.approved("").is_err());
    }
    let patch = revision("Size: 55")?;
    let mut program = parse_native(&p.entries[&99].raw)?;
    let row = before
        .working
        .controls
        .iter()
        .find(|r| r.address == [0, 6, 2])
        .unwrap();
    let input = crate::h90::models::BOOK
        .named("Room")
        .unwrap()
        .working_input('A', 2)
        .unwrap();
    let base = program.algorithm_data[&'A']["size"].as_f64().unwrap();
    assert!(before.input_status(input, row, &program).is_ok());
    let fraction = base.next_up();
    assert_eq!(fraction as f32, base as f32);
    program
        .algorithm_data
        .get_mut(&'A')
        .unwrap()
        .insert("size".into(), json!(fraction));
    assert_eq!(
        before.input_status(input, row, &program),
        Err("requires_reversible_whole_number")
    );
    let (manual, _) = observation(&p, Some(1), &[([0, 6, 0], 32.)])?;
    let (changed, _) = observation(&p, Some(1), &[([0, 6, 0], 32.), ([0, 6, 2], 55.)])?;
    let edit = approve(&manual, &patch)?;
    edit.verify(
        &changed,
        &knob_events(&before.working.id, 99, [0, 6, 2], "size", 55),
    )?;
    assert!(changed.active_save(&before, &patch, "bound", 1).is_err());
    let after_unrelated = changed.tone_update(&revision("Mix: 29")?, Some((&changed, &patch)))?;
    assert_eq!(
        after_unrelated.review()["blockers"][0]["reason"],
        "manual_conflict"
    );
    let rewrite = revision("Size: 50")?;
    let conflict = changed.tone_update(&rewrite, Some((&manual, &patch)))?;
    assert_eq!(
        conflict.review()["blockers"][0]["reason"],
        "manual_conflict"
    );
    let row = before
        .working
        .controls
        .iter_mut()
        .find(|r| r.address == [0, 6, 2])
        .unwrap();
    row.object = "tjknobs-knob9".into();
    assert_eq!(
        before.tone_update(&patch, None)?.review()["blockers"][0]["reason"],
        "unresolved_working_state"
    );
    let row = before
        .working
        .controls
        .iter_mut()
        .find(|r| r.address == [0, 4, 4])
        .unwrap();
    row.value = json!(1);
    assert_eq!(
        before.tone_update(&patch, None)?.review()["blockers"][0]["reason"],
        "unverified_tempo_mode"
    );
    Ok(())
}
