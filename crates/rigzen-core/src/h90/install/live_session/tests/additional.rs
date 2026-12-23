use super::*;

#[test]
fn proposal_needs_both_points_on_the_exact_legacy_grid() -> Result<()> {
    let rig = Rig::new()?;
    let mut trial = trial_session(&rig)?.trials.remove(0);
    let at = [0, 6, 1];
    let sample = |value, position| -> Result<wire_live::Sample> {
        let mut s = wire_live::Sample::measured_point(at, "Delay Mix", "tjknobs-knob9", 4., 0.5)?;
        s.row.min = 0.;
        s.row.max = 100.;
        s.row.resolution = Some(0.01);
        s.row.value = value;
        s.row.position = Some(position);
        s.row.display = Some(value.to_string());
        Ok(s)
    };
    let t = &mut trial.target;
    t.algorithm = "Mod Delay".into();
    t.control = "Delay Mix".into();
    t.draft_control = Some("Delay Mix");
    t.address = at;
    t.current = 0.;
    t.position = Some(0.);
    t.min = 0.;
    t.max = 100.;
    trial.position = 0.75;
    let mut pair = t.clone();
    pair.points = Some(Box::new([sample(0., 0.)?, sample(75., 0.75)?]));
    let extra = trial
        .additional(&pair)
        .context("missing exact alternate quarter")?;
    assert_eq!(extra.position, 0.25);
    assert!(extra.standalone && !extra.replay_only);
    assert!(extra.additional(&pair).is_none());
    for alter in [
        |t: &mut Target| t.draft_control = None,
        |t: &mut Target| t.points.as_mut().unwrap()[1].row.value = 74.,
        |t: &mut Target| t.points.as_mut().unwrap()[0].row.resolution = Some(0.001),
        |t: &mut Target| t.points.as_mut().unwrap()[0].row.object.push('x'),
        |t: &mut Target| t.points.as_mut().unwrap()[0].row.legacy_position = false,
    ] {
        let mut bad = pair.clone();
        alter(&mut bad);
        assert!(trial.additional(&bad).is_none());
    }
    trial.standalone = true;
    assert!(trial.additional(&pair).is_none());
    trial.standalone = false;
    trial.replay_only = true;
    assert!(trial.additional(&pair).is_none());
    Ok(())
}

// Isolate the journal checks from the profile gate above. Size has an
// intentionally arbitrary synthetic taper and never qualifies on its own.
fn measured(rig: &Rig) -> Result<LiveSession> {
    let mut session = trial_session(rig)?;
    let first = session.position_exercise(None)?;
    let mut plan = session.plan(&first)?;
    let point = rig.marked(&[(SIZE, 32.)])?;
    let back = rig.marked(&[])?;
    plan.observe(&rig.events(SIZE, 32), &point, Some(&point))?;
    plan.observe(&rig.events(SIZE, 40), &back, None)?;
    plan.finish(&mut session, rig.read(&back)?)?;
    let size = session
        .targets
        .iter_mut()
        .find(|t| t.address == SIZE)
        .unwrap();
    // A real writable source field exercises the working-only save guard.
    size.draft_control = Some("Size");
    let target = size.clone();
    assert!(session.trials.is_empty());
    session.trials.push(live_targets::Trial {
        target,
        position: 0.75,
        standalone: true,
        replay_only: false,
    });
    Ok(session)
}

fn setting(value: f64) -> LiveRequest {
    LiveRequest::Change {
        changes: vec![change("Size", value)],
    }
}

fn knob(session: &LiveSession) -> Result<Value> {
    Ok(session.controls()?["controls"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["address"] == json!(SIZE))
        .unwrap()
        .clone())
}

#[test]
fn only_a_separate_reversed_trial_grants_one_more_exact_working_value() -> Result<()> {
    let rig = Rig::new()?;
    let mut session = measured(&rig)?;
    let prior = knob(&session)?;
    assert_eq!(prior["allowed_values"], json!([40., 32.]));
    assert_eq!(prior["additional_position_trial"]["value"], 0.75);
    assert!(session.position_exercise(None).is_err());
    for batch in [
        vec![change("Size", 0.74)],
        vec![change("Size", 0.75), change("Mix", 0.25)],
    ] {
        assert!(
            session
                .plan(&session.position_exercise(Some(batch))?)
                .is_err()
        );
    }
    let probe = session.position_exercise(Some(vec![change("Size", 0.75)]))?;
    let mut plan = session.plan(&probe)?;
    let initial = serde_json::to_vec_pretty(plan.review())?;
    let mut replay = session.replay_plan(&probe, &initial)?;
    assert!(replay.next_write().is_err());
    assert!(trial_session(&rig)?.replay_plan(&probe, &initial).is_err());
    let point = rig.marked(&[(SIZE, 96.)])?;
    let back = rig.marked(&[])?;
    let forward = rig.events(SIZE, 96);
    let reverse = rig.events(SIZE, 40);
    assert!(
        session
            .plan(&probe)?
            .observe(&forward, &point, Some(&back))
            .is_err()
    );
    plan.observe(&forward, &point, Some(&point))?;
    assert!(session.plan(&setting(96.)).is_err());
    plan.observe(&reverse, &back, None)?;
    let receipt = plan.finish(&mut session, rig.read(&back)?)?;
    assert_eq!(receipt["additional_point"]["accepted"], true);
    assert_eq!(receipt["verification"]["working_restored"], true);
    let mut second = measured(&rig)?;
    replay.observe(&forward, &point, Some(&point))?;
    replay.observe(&reverse, &back, None)?;
    assert_eq!(replay.finish(&mut second, rig.read(&back)?)?, receipt);
    assert_eq!(second.controls()?, session.controls()?);
    let row = knob(&session)?;
    assert_eq!(row["allowed_values"], json!([40., 32., 96.]));
    assert_eq!(row["measured_points"], prior["measured_points"]);
    assert_eq!(row["additional_measured_point"]["save_allowed"], false);
    assert!(row.get("additional_position_trial").is_none());
    assert!(session.plan(&probe).is_err());
    for bad in [0.75, 95., 96.00000001, 97.] {
        assert!(session.plan(&setting(bad)).is_err());
    }
    let mut edit = session.plan(&setting(96.))?;
    assert_eq!(edit.review()["steps"][0]["position"], 0.75);
    assert_eq!(
        edit.preview_with_saving(&session, &rig.library)?["save_projection"]["status"],
        "working_only"
    );
    edit.observe(&forward, &point, None)?;
    edit.finish(&mut session, rig.read(&point)?)?;
    assert!(session.plan(&setting(96.))?.is_empty());
    let tone = session.tone()?;
    let parsed = LiveTone::parse(tone["yaml"].as_str().unwrap().as_bytes())?;
    assert!(session.plan(&session.tone_request(&parsed)?)?.is_empty());
    assert!(session.check_new_save().is_err());
    assert!(
        session
            .resolve_program(&rig.library, &parsed, None)
            .is_err()
    );
    for staged in [None, Some(Vec::new())] {
        let error = session
            .prepare_save(&parsed, &rig.library, "New", 43, staged)
            .err()
            .unwrap();
        assert!(error.to_string().contains("additional H90 measurement"));
    }
    let report = session.controls_with_saving(&rig.library)?;
    let size = report["controls"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["address"] == json!(SIZE))
        .unwrap();
    assert_eq!(size["save_probe"], "native_roundtrip");
    assert_eq!(size["save_probe_value"], 32.);
    assert_eq!(report["save_projection"]["status"], "working_only");
    let unrelated = session
        .plan(&request(15.))?
        .preview_with_saving(&session, &rig.library)?;
    assert_eq!(unrelated["save_projection"]["status"], "working_only");
    // A new point cannot poison the original choices, or become savable
    // by moving to a supported setting and back.
    for (value, expected) in [
        (32u8, "native_roundtrip"),
        (40, "unchanged"),
        (96, "working_only"),
    ] {
        let mut edit = session.plan(&setting(f64::from(value)))?;
        assert_eq!(
            edit.preview_with_saving(&session, &rig.library)?["save_projection"]["status"],
            expected
        );
        let raw = if value == 40 {
            back.clone()
        } else {
            rig.marked(&[(SIZE, f32::from(value))])?
        };
        edit.observe(&rig.events(SIZE, value), &raw, None)?;
        edit.finish(&mut session, rig.read(&raw)?)?;
        assert_eq!(session.check_new_save().is_ok(), value != 96);
    }
    let mut restore = session.plan(&LiveRequest::Restore {})?;
    restore.observe(&reverse, &back, None)?;
    restore.finish(&mut session, rig.read(&back)?)?;
    session.restored()?;
    assert_eq!(
        session.plan(&setting(32.))?.review()["steps"][0]["position"],
        0.25
    );
    Ok(())
}

#[test]
fn extra_proposal_excludes_manual_changes_and_dependent_controls() -> Result<()> {
    let rig = Rig::new()?;
    let mut session = measured(&rig)?;
    let probe = session.position_exercise(Some(vec![change("Size", 0.75)]))?;
    session.refresh(rig.read(&rig.marked(&[(MIX, 17.)])?)?)?;
    assert!(knob(&session)?.get("additional_position_trial").is_none());
    assert!(session.plan(&probe).is_err());
    session.refresh(rig.read(&rig.marked(&[])?)?)?;
    let size = session
        .targets
        .iter_mut()
        .find(|t| t.address == SIZE)
        .unwrap();
    size.algorithm = "HotSawz".into();
    size.control = "Attack".into();
    session.trials[0].target = size.clone();
    let probe = session.position_exercise(Some(vec![change("Attack", 0.75)]))?;
    assert!(knob(&session)?.get("additional_position_trial").is_none());
    assert!(session.plan(&probe).is_err());
    Ok(())
}

#[test]
fn interrupted_extra_has_one_restore_and_no_grant() -> Result<()> {
    let rig = Rig::new()?;
    let mut session = measured(&rig)?;
    let probe = session.position_exercise(Some(vec![change("Size", 0.75)]))?;
    let initial = serde_json::to_vec_pretty(session.plan(&probe)?.review())?;
    let mut replay = session.replay_plan(&probe, &initial)?;
    let point = rig.marked(&[(SIZE, 96.)])?;
    let back = rig.marked(&[])?;
    replay.observe(&rig.events(SIZE, 96), &point, Some(&point))?;
    replay.rechecked_position_probe(&mut session, rig.read(&point)?, rig.read(&point)?)?;
    assert!(session.restore_only);
    assert!(session.plan(&probe).is_err());
    assert!(session.plan(&setting(96.)).is_err());
    let mut restore = session.plan(&LiveRequest::Restore {})?;
    assert_eq!(restore.len(), 1);
    restore.observe(&rig.events(SIZE, 40), &back, None)?;
    restore.finish(&mut session, rig.read(&back)?)?;
    session.restored()?;
    assert!(session.plan(&setting(96.)).is_err());
    assert_eq!(knob(&session)?["allowed_values"], json!([40., 32.]));
    Ok(())
}

#[test]
fn ambiguous_new_display_or_scalar_does_not_replace_prior_pair() -> Result<()> {
    let rig = Rig::new()?;
    for display in [false, true] {
        let mut session = measured(&rig)?;
        let old = &mut session.trials[0].target.points.as_mut().unwrap()[1].row;
        if display {
            old.display = Some("96".into())
        } else {
            old.value = 96.
        }
        let probe = session.position_exercise(Some(vec![change("Size", 0.75)]))?;
        let point = rig.marked(&[(SIZE, 96.)])?;
        let back = rig.marked(&[])?;
        let mut plan = session.plan(&probe)?;
        plan.observe(&rig.events(SIZE, 96), &point, Some(&point))?;
        plan.observe(&rig.events(SIZE, 40), &back, None)?;
        let receipt = plan.finish(&mut session, rig.read(&back)?)?;
        assert_eq!(receipt["additional_point"]["accepted"], false);
        assert!(session.plan(&setting(96.)).is_err());
        assert!(session.plan(&setting(32.)).is_ok());
        session.restored()?;
    }
    Ok(())
}
