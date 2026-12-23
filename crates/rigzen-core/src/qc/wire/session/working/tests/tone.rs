//! Independent synthetic readbacks through the same permits as the Windows
//! transport. No program, catalog or setting is loaded from a private rig.
use super::*;
use crate::{
    qc::wire::{CreatedGrid, WorkingPermit},
    tone::{Session, Start, Tone},
};

fn initial() -> Result<Tone> {
    Tone::parse(b"format: rigzen.tone\nversion: 1\nname: Stage\nblocks:\n  R1C1: {id: 1181, controls: {VOLUME: 3.25}}\n")
}
fn alternate(t: u64, pc_zero: bool) -> Result<Qc> {
    let mut p = prior()?;
    p.midi_messages[0] = if pc_zero { pc(0) } else { Default::default() };
    make_capture(t, listing(), 0, "Prior", p.encode_to_vec())
}
fn start(pc_zero: bool) -> Result<Start> {
    initial()?.start(alternate(1, pc_zero)?, alternate(2, pc_zero)?, 7)
}
fn build_id(report: &serde_json::Value) -> String {
    report["build_id"].as_str().unwrap().to_owned()
}

fn exercise(
    mut permit: WorkingPermit,
    mut observe: impl FnMut(usize) -> Result<VacantGrid>,
) -> Result<(Vec<u8>, Vec<u8>)> {
    let record = permit.record()?;
    permit.begin(observe(0)?)?;
    for n in 1..=permit.count() {
        let (command, body) = permit.request(n as u64)?;
        assert_eq!(command, crate::qc::wire::GRID);
        assert!(body.len() < 128);
        permit.accept(observe(n)?)?;
    }
    Ok((
        record,
        serde_json::to_vec_pretty(&permit.completed_report()?)?,
    ))
}

fn placed(pc_zero: bool) -> Result<Session> {
    let make = || -> Result<_> {
        let s = start(pc_zero)?;
        let id = s.review()["start_id"].as_str().unwrap().to_owned();
        s.placement(&id, alternate(3, pc_zero)?, sample(4, 0)?)
    };
    let plan = make()?;
    assert_eq!(plan.review()["request_count"], 2);
    let observe = |n: usize| sample(5 + n as u64, n as u8);
    let id = build_id(plan.review());
    let (record, receipt) = exercise(plan.authorize(&id)?, observe)?;
    make()?.verify(&record, &receipt, observe, sample(8, 2)?)
}

fn changed(n: usize) -> Result<Preset> {
    let mut p = buffer(2)?;
    for (i, value) in [(0, 0.25), (2, 0.5), (3, 0.75), (1, 1.0)]
        .into_iter()
        .take(n)
    {
        p.chains[0].models[0].params[i].param_values = vec![ParamValue::from_float(value); 8];
    }
    Ok(p)
}
fn requested(n: usize) -> Result<Tone> {
    let mut t = initial()?;
    for (key, v) in [
        ("BASS", json!(5.5)),
        ("TREBLE", json!(7.75)),
        ("BRIGHT", json!(true)),
    ]
    .into_iter()
    .take(n.saturating_sub(1))
    {
        t = t.revise("R1C1", key, None, v)?;
    }
    Ok(t)
}
fn turn(s: Session, n: usize) -> Result<crate::tone::Update> {
    if n == 1 {
        s.initial()
    } else {
        s.preview(
            &requested(n)?,
            observation(n as u64 * 10, true, changed(n - 1)?, 0)?,
        )
    }
}

fn edited(pc_zero: bool, count: usize) -> Result<Session> {
    let mut primary = placed(pc_zero)?;
    let mut history = Vec::<(Vec<u8>, Vec<u8>)>::new();
    for n in 1..=count {
        let update = turn(primary, n)?;
        assert_eq!(update.review()["request_count"], 1);
        let id = build_id(update.review());
        let read =
            |i: usize| observation(n as u64 * 10 + 1 + i as u64, true, changed(n - 1 + i)?, 0);
        history.push(exercise(update.authorize(&id)?, read)?);
        // Reopen from the initial readbacks, never from a claimed receipt.
        primary = placed(pc_zero)?;
        for (i, (record, receipt)) in history.iter().enumerate() {
            let k = i + 1;
            let t = k as u64 * 10;
            primary = turn(primary, k)?.verify(
                Some((record, receipt)),
                |j| observation(t + 1 + j as u64, true, changed(k - 1 + j)?, 0),
                observation(t + 3, true, changed(k)?, 0)?,
            )?;
        }
    }
    Ok(primary)
}

#[test]
fn placement_and_revisions_reuse_one_guarded_grid_then_create_and_recall() -> Result<()> {
    let session = edited(false, 4)?;
    assert_eq!(session.position(), 7);
    assert_eq!(
        session.status()?["insertion_defaults"]["R1C1"]["controls"]["VOLUME"],
        1.
    );
    assert_eq!(
        session.status()?["working"]["R1C1"]["controls"]["VOLUME"],
        3.25
    );
    let final_tone = requested(4)?;
    let noop = session.preview(&final_tone, observation(44, true, changed(4)?, 0)?)?;
    assert_eq!(noop.review()["request_count"], 0);
    let session = noop.verify(
        None,
        |_| unreachable!(),
        observation(45, true, changed(4)?, 0)?,
    )?;
    let resolved = session.resolve_sound(&final_tone.id()?)?;
    assert!(resolved.yaml.is_some(), "{:?}", resolved.reconstruction);
    let save = session.save_plan(&final_tone)?;
    let review = save.review();
    assert_eq!(review["reads_h90"], false);
    assert_eq!(review["create_count"], 1);
    assert_eq!(review["selection_count"], 2);
    assert!(save.expected_program(true).is_err());
    let id = review["save_id"].as_str().unwrap();
    assert!(save.authorize(&build_id_for_start()?).is_err());
    assert!(
        save.verify_tone_before_save(id, &observation(46, true, changed(3)?, 0)?)
            .is_err()
    );
    save.verify_tone_before_save(id, &observation(47, true, changed(4)?, 0)?)?;
    let permit = save.authorize(id)?;
    let created = |time: u64| -> Result<CreatedGrid> {
        Ok(CreatedGrid {
            state: Observation {
                device: device(),
                observed_us: time,
                position: 7,
                active_scene: 0,
                dirty: false,
            },
            preset: changed(4)?.encode_to_vec(),
            listing: saved_listing(Fault::None),
            catalog: working_catalog(),
        })
    };
    let after = created(51)?;
    assert!(
        permit
            .verify(&observation(50, true, changed(3)?, 0)?, &after)
            .is_err()
    );
    permit.verify(&observation(50, true, changed(4)?, 0)?, &after)?;
    let away = |time| -> Result<Qc> {
        let mut p = prior()?;
        p.midi_messages[0] = Default::default();
        make_capture(
            time,
            saved_listing(Fault::None),
            0,
            "Prior",
            p.encode_to_vec(),
        )
    };
    let back = |n| -> Result<Qc> {
        let mut p = changed(n)?;
        p.name = "Stage".into();
        make_capture(
            59,
            saved_listing(Fault::None),
            7,
            "Stage",
            p.encode_to_vec(),
        )
    };
    permit.leave(&after)?.verify(&created(52)?, &away(53)?)?;
    let selection = permit.return_selection(&after, &away(53)?, away(54)?)?;
    selection.verify_named(&away(55)?, &back(4)?)?;
    assert!(save.verify_recall(&after, &away(53)?, &back(3)?).is_err());
    assert_eq!(
        save.verify_recall(&after, &away(53)?, &back(4)?)?["persisted_across_recall"],
        true
    );
    Ok(())
}

fn build_id_for_start() -> Result<String> {
    Ok(start(false)?.review()["start_id"]
        .as_str()
        .unwrap()
        .to_owned())
}

#[test]
fn a_manual_setting_can_be_kept_and_adopted_without_writing_it_back() -> Result<()> {
    // The observed BASS move is the only difference from revision one.
    let observe = |time| observation(time, true, changed(2)?, 0);
    let pending = || -> Result<Session> {
        let turn = edited(false, 1)?.preview(&initial()?, observe(14)?)?;
        assert_eq!(turn.review()["working_changed_since_last_revision"], true);
        assert_eq!(turn.review()["request_count"], 0);
        turn.verify(None, |_| unreachable!(), observe(15)?)
    };
    let s = pending()?;
    let info = s.status()?;
    assert_eq!(info["pending_manual_changes"][0]["control"], "R1C1.BASS");
    assert_eq!(info["working"]["R1C1"]["controls"]["BASS"], 5.5);
    let proposal = &info["manual_revision"];
    assert_eq!(proposal["status"], "proposed");
    assert_eq!(proposal["device_access"], false);
    assert_eq!(proposal["requires_fresh_preview"], true);
    let accepted = Tone::parse(proposal["yaml"].as_str().unwrap().as_bytes())?;
    assert_eq!(accepted.id()?, requested(2)?.id()?);
    assert_eq!(info["definition_id"], initial()?.id()?);
    assert_eq!(s.status()?, info);
    assert!(s.resolve_sound(&initial()?.id()?).is_err());
    assert!(s.save_plan(&initial()?).is_err());

    let different = initial()?.revise("R1C1", "BASS", None, json!(6.0))?;
    let competing = pending()?.preview(&different, observe(16)?)?;
    assert_eq!(competing.review()["can_apply"], false);
    assert!(
        competing
            .verify(None, |_| unreachable!(), observe(17)?)
            .is_err()
    );

    let cached = pending()?.preview_cached(&accepted)?;
    let adopt = pending()?.preview(&accepted, observe(16)?)?;
    adopt.require_safe_adoption(&cached)?;
    assert_eq!(adopt.review()["request_count"], 0);
    let key = adopt.review()["preview_id"].as_str().unwrap();
    // The player returns the knob to its original position after the
    // review. Never let that zero-write preview become a write permit.
    let moved = pending()?.preview(&accepted, observation(17, true, changed(1)?, 0)?)?;
    assert!(moved.require_preview(key).is_err());
    assert_eq!(moved.review()["request_count"], 1);
    assert!(moved.require_safe_adoption(&cached).is_err());
    let adopted = adopt.verify(None, |_| unreachable!(), observe(17)?)?;
    let status = adopted.status()?;
    assert_eq!(status["pending_manual_changes"], json!([]));
    assert!(status.get("manual_revision").is_none());
    adopted.save_plan(&accepted)?;
    Ok(())
}

pub(super) fn cabinet(changed: bool) -> Block {
    use qc::models::{Domain, fields};
    let mut model = Block {
        hash: 12079,
        notify_flag: Some(false),
        sidechain_sink_flag: Some(false),
        sidechain_source_flag: Some(false),
        ..Default::default()
    };
    let layout = fields(model.hash).unwrap();
    for i in 0..=layout.len() {
        let value = match layout.get(i).map(|c| &c.domain) {
            Some(Domain::Mic) => {
                json!({"string_value": if changed && i==1 {"Series_Example_B"} else {"Series_Example_A"}})
            }
            Some(Domain::Native {
                empty_string: true, ..
            }) => json!({"string_value":""}),
            _ => json!({"float_value":0.0}),
        };
        model.params.push(qc::preset::Param {
            expression: Some(0),
            expression_min: Some(0.),
            expression_max: Some(1.),
            param_values: vec![serde_json::from_value(value).unwrap(); 8],
            ..Default::default()
        });
    }
    model
}

#[test]
fn a_second_insertion_checks_its_own_defaults_and_preserves_an_edited_mic() -> Result<()> {
    let menu = crate::tone::MicMap::parse(&serde_json::to_vec(&json!({
        "format":"rigzen.mics","version":1,"firmware":firmware::COROS,
        "cabinets":[{"id":12079,"model":qc::models::model(12079).unwrap().name,
            "selectors":{"IR SELECTOR [1]":[{"label":"A","key":"Series_Example_A"},{"label":"B","key":"Series_Example_B"}]}}]
    }))?)?;
    let mut doc = json!({"format":"rigzen.tone","version":1,"name":"Stage","blocks":{}});
    doc["blocks"]["R1C2"] = json!({"id":12079,"controls":{"IR SELECTOR [1]":{"label":"B"}}});
    let tone = Tone::parse_with_mics(&serde_json::to_vec(&doc)?, &menu)?;
    let grid = |time, first: Option<bool>, second: Option<bool>| {
        let mut p = buffer(1)?;
        for (i, key) in [(1, first), (4, second)] {
            if let Some(key) = key {
                p.chains[0].models[i] = cabinet(key);
                p.bypass[0].columns[i].scene_mode = Some(false);
            }
        }
        observation(time, true, p, 0)
    };
    let placement = || {
        let start = tone.start(alternate(1, false)?, alternate(2, false)?, 7)?;
        let id = start.review()["start_id"].as_str().unwrap().to_owned();
        start.placement(&id, alternate(3, false)?, sample(4, 0)?)
    };
    let id = build_id(placement()?.review());
    let place = |i: usize| {
        if i < 2 {
            sample(5 + i as u64, i as u8)
        } else {
            grid(7, Some(false), None)
        }
    };
    let (intent, receipt) = exercise(placement()?.authorize(&id)?, place)?;
    let update = || {
        placement()?
            .verify(&intent, &receipt, place, grid(8, Some(false), None)?)?
            .initial()
    };
    let change = update()?;
    assert_eq!(change.review()["request_count"], 1);
    assert_eq!(change.review()["changes"][0]["value"], "Series_Example_B");
    let read = |i: usize| grid(18 + i as u64, Some(i > 0), None);
    let key = build_id(change.review());
    let (record, result) = exercise(change.authorize(&key)?, read)?;
    let applied = || update()?.verify(Some((&record, &result)), read, grid(20, Some(true), None)?);
    assert_eq!(applied()?.preview_cached(&tone)?["request_count"], 0);
    doc["blocks"]["R1C5"] = json!({"id":12079});
    let next = Tone::parse_with_mics(&serde_json::to_vec(&doc)?, &menu)?;
    let add = || applied()?.insertion(&next, grid(21, Some(true), None)?);
    let preview = add()?.review()["preview_id"].as_str().unwrap().to_owned();
    let second = |i: usize| grid(22 + i as u64, Some(true), (i > 0).then_some(false));
    let (intent, receipt) = exercise(add()?.authorize(&preview)?, second)?;
    let done = add()?.verify(
        &intent,
        &receipt,
        second,
        grid(24, Some(true), Some(false))?,
    )?;
    assert_eq!(done.review()["request_count"], 0);
    let mut bad = add()?.authorize(&preview)?;
    bad.begin(second(0)?)?;
    assert!(bad.accept(grid(23, Some(true), Some(true))?).is_err());
    Ok(())
}

fn expanded() -> Result<Tone> {
    let mut doc = serde_json::to_value(initial()?)?;
    doc["blocks"]["R1C4"] = json!({"id":1181,"controls":{"TREBLE":7.75}});
    Tone::parse(&serde_json::to_vec(&doc)?)
}

// A manually changed control on the old model and a distinct observed
// insertion default on the new one. Neither may be reset by the revision.
fn with_insert(settings: bool) -> Result<Preset> {
    let mut p = changed(2)?;
    let mut model = buffer(2)?.chains[0].models.remove(0);
    model.params[3].param_values =
        vec![ParamValue::from_float(if settings { 0.75 } else { 0.5 }); 8];
    p.chains[0].models[3] = model;
    p.bypass[0].columns[3].scene_mode = Some(false);
    p.layout_code_1 = vec![2];
    Ok(p)
}

#[test]
fn insertion_replays_only_new_cells_then_uses_their_observed_defaults() -> Result<()> {
    let tone = expanded()?;
    let plan = |n| edited(false, 1)?.insertion(&tone, observation(n, true, changed(2)?, 0)?);
    let first = plan(14)?;
    let id = first.review()["preview_id"].as_str().unwrap();
    assert_eq!(first.review()["grid"], json!({"R1C4":1181}));
    assert_eq!(first.review()["request_count"], 1);
    assert_eq!(
        first.review()["pending_manual_changes"][0]["control"],
        "R1C1.BASS"
    );
    assert!(
        first
            .require_preview(first.review()["start_id"].as_str().unwrap())
            .is_err()
    );
    let placement = |i: usize| {
        observation(
            16 + i as u64,
            true,
            if i == 0 {
                changed(2)?
            } else {
                with_insert(false)?
            },
            0,
        )
    };
    let (intent, receipt) = exercise(plan(15)?.authorize(id)?, placement)?;
    let update = || {
        plan(15)?.verify(
            &intent,
            &receipt,
            placement,
            observation(18, true, with_insert(false)?, 0)?,
        )
    };
    let apply = update()?;
    assert_eq!(apply.review()["previous_definition_id"], initial()?.id()?);
    assert_eq!(apply.review()["insertion_preview_id"], id);
    assert_eq!(apply.review()["request_count"], 1);
    assert_eq!(apply.review()["changes"][0]["at"], "R1C4");
    assert_eq!(apply.review()["changes"][0]["from"], 5.5);
    let key = build_id(apply.review());
    let read = |i: usize| observation(19 + i as u64, true, with_insert(i == 1)?, 0);
    let (record, resp) = exercise(apply.authorize(&key)?, read)?;
    let live = update()?.verify(
        Some((&record, &resp)),
        read,
        observation(21, true, with_insert(true)?, 0)?,
    )?;
    let info = live.status()?;
    assert_eq!(info["revision"], 2);
    assert_eq!(info["working"]["R1C1"]["controls"]["BASS"], 5.5);
    assert_eq!(
        info["insertion_defaults"]["R1C4"]["controls"]["TREBLE"],
        5.5
    );
    assert_eq!(info["insertion_defaults"]["R1C1"]["controls"]["VOLUME"], 1.);
    assert_eq!(live.preview_cached(&tone)?["request_count"], 0);
    let mut doc = serde_json::to_value(&tone)?;
    doc["blocks"]["R1C4"]
        .as_object_mut()
        .unwrap()
        .remove("controls");
    let reset = live.preview_cached(&Tone::parse(&serde_json::to_vec(&doc)?)?)?;
    assert_eq!(reset["changes"][0]["value"], 5.5);
    assert!(live.save_plan(&tone).is_err());
    Ok(())
}

#[test]
fn insertion_cannot_displace_a_model_or_ignore_a_conflict_or_stale_review() -> Result<()> {
    let tone = expanded()?;
    let before = edited(false, 1)?.preview_cached(&tone)?;
    let check = |t: &Tone| edited(false, 1)?.insertion(t, observation(15, true, changed(2)?, 0)?);
    let requested = tone.revise("R1C1", "BASS", None, json!(7))?;
    let conflict = check(&requested)?;
    let key = conflict.review()["preview_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(conflict.review()["can_apply"], false);
    assert!(conflict.authorize(&key).is_err());
    assert!(
        check(&tone)?
            .authorize(before["preview_id"].as_str().unwrap())
            .is_err()
    );
    assert!(
        edited(false, 1)?
            .insertion(&tone, observation(15, true, with_insert(false)?, 0)?)
            .is_err()
    );
    let plan = check(&tone)?;
    let id = plan.review()["preview_id"].as_str().unwrap().to_string();
    let mut permit = plan.authorize(&id)?;
    permit.begin(observation(16, true, changed(2)?, 0)?)?;
    let mut drift = with_insert(false)?;
    drift.chains[0].models[0].params[2].param_values = vec![ParamValue::from_float(0.25); 8];
    assert!(permit.accept(observation(17, true, drift, 0)?).is_err());
    let mut absent = serde_json::to_value(&tone)?;
    absent["blocks"]["R1C4"] = json!({"id":8012});
    let unsupported = Tone::parse(&serde_json::to_vec(&absent)?)?;
    assert!(edited(false, 1)?.preview_cached(&unsupported).is_err());
    Ok(())
}

#[test]
fn assistant_preview_requires_the_exact_working_state_but_allows_a_fresh_read() -> Result<()> {
    let proposed = requested(2)?;
    let check = |when, p| edited(false, 1)?.preview(&proposed, observation(when, true, p, 0)?);
    let first = check(14, changed(1)?)?;
    let id = first.review()["preview_id"].as_str().unwrap();
    let later = check(15, changed(1)?)?;
    later.require_preview(id)?;
    assert_ne!(first.review()["build_id"], later.review()["build_id"]);
    let mut manual = changed(1)?;
    manual.chains[0].models[0].params[3].param_values = vec![ParamValue::from_float(0.75); 8];
    let moved = check(16, manual)?;
    assert!(moved.require_preview(id).is_err());
    assert_eq!(moved.review()["can_apply"], true);
    assert_eq!(
        moved.review()["pending_manual_changes"][0]["control"],
        "R1C1.TREBLE"
    );
    assert!(
        edited(false, 2)?
            .preview(&requested(3)?, observation(24, true, changed(2)?, 0)?)?
            .require_preview(id)
            .is_err()
    );
    Ok(())
}

#[test]
fn cannot_reuse_a_start_or_reset_pending_work_and_pc_zero_is_not_silent() -> Result<()> {
    assert!(start(false)?.selection("stale").is_err());
    let id = build_id_for_start()?;
    assert!(
        start(false)?
            .placement(&id, alternate(3, false)?, sample(4, 2)?)
            .is_err()
    );
    assert!(
        start(true)?
            .placement(&id, alternate(3, true)?, sample(4, 0)?)
            .is_err()
    );
    assert_eq!(start(true)?.review()["qc_only_recall_available"], false);
    assert!(edited(true, 1)?.save_plan(&initial()?).is_err());
    assert!(
        edited(false, 1)?
            .preview(&requested(2)?, observation(14, true, changed(1)?, 1)?)
            .is_err()
    );
    let mut altered = changed(1)?;
    altered.midi_messages[0] = pc(0);
    assert!(
        edited(false, 1)?
            .preview(&initial()?, observation(14, true, altered, 0)?)
            .is_err()
    );
    let update = turn(edited(false, 1)?, 2)?;
    let id = build_id(update.review());
    let mut permit = update.authorize(&id)?;
    permit.begin(observation(21, true, changed(1)?, 0)?)?;
    assert!(
        permit
            .accept(observation(22, true, changed(3)?, 0)?)
            .is_err()
    );
    Ok(())
}

// A blank with independent splitter and mixer defaults. The receiver
// applies one operation at a time, without consulting the placement plan.
fn parallel_grid(n: usize) -> Result<Preset> {
    let mut p = serial_buffer(n.min(2))?;
    let mut simple = Block::decode(p.chains[0].splitter[0].encode_to_vec().as_slice())?;
    let mut combined = Block::decode(simple.encode_to_vec().as_slice())?;
    combined.hash = 10004;
    for _ in 3..8 {
        let data = combined.params[0].encode_to_vec();
        combined
            .params
            .push(qc::preset::Param::decode(data.as_slice())?);
    }
    for f in [&mut simple.params[0], &mut combined.params[2]] {
        f.param_values = vec![ParamValue::from_float(0.5); 8];
    }
    let mixer = Block::decode(p.chains[0].mixer[0].encode_to_vec().as_slice())?;
    let downstream = &mut p.chains[2];
    downstream.splitter = vec![simple];
    downstream.combined_splitter = vec![combined];
    downstream.mixer = vec![mixer];
    downstream.split_bypass = vec![qc::preset::Flag { bypass: false }; 8];
    downstream.mix_bypass = vec![qc::preset::Flag { bypass: false }; 8];
    if n >= 3 {
        downstream.split_control_points = vec![Split { split: 1, mix: 5 }];
    }
    let model = buffer(2)?.chains[0].models[0].encode_to_vec();
    for (row, col) in [(0, 0), (2, 1), (3, 4), (2, 7)]
        .into_iter()
        .take(n.saturating_sub(3))
    {
        p.chains[row].models[col] = Block::decode(model.as_slice())?;
        p.bypass[row].columns[col].scene_mode = Some(false);
    }
    Ok(p)
}

#[test]
fn parallel_placement_is_bound_to_the_split_and_stops_on_neighbor_drift() -> Result<()> {
    let tone = Tone::parse(
        br#"format: rigzen.tone
version: 1
name: Two paths
parallel: {split: 2, merge: 6}
blocks:
  R1C1: {id: 1181}
  R3C2: {id: 1181}
  R3C8: {id: 1181}
  R4C5: {id: 1181}
"#,
    )?;
    let check = tone.check_against(Some(&working_catalog()))?;
    assert_eq!(check["target_catalog"]["status"], "checked_declarations");
    assert_eq!(check["target_catalog"]["licenses_confirmed"], false);
    assert_eq!(check["device_access"], false);
    let missing = crate::qc::source::repository::tests::example("abc", false);
    assert!(initial()?.check_against(Some(&missing)).is_ok());
    assert!(
        tone.check_against(Some(&missing))
            .unwrap_err()
            .to_string()
            .contains("10004")
    );
    let make = |blank: Preset| -> Result<_> {
        let start = tone.start(alternate(1, false)?, alternate(2, false)?, 7)?;
        assert_eq!(start.review()["routing"], "linked_parallel");
        let key = start.review()["start_id"].as_str().unwrap().to_owned();
        start.placement(&key, alternate(3, false)?, observation(4, false, blank, 0)?)
    };
    let mut altered = parallel_grid(0)?;
    altered.chains[2].split_bypass[3].bypass = true;
    assert!(make(altered).is_err());
    let plan = make(parallel_grid(0)?)?;
    let key = build_id(plan.review());
    assert_eq!(plan.review()["request_count"], 7);
    let observe = |n: usize| observation(5 + n as u64, n > 0, parallel_grid(n)?, 0);
    let (record, receipt) = exercise(plan.authorize(&key)?, observe)?;
    let verified = make(parallel_grid(0)?)?.verify(
        &record,
        &receipt,
        observe,
        observation(14, true, parallel_grid(7)?, 0)?,
    )?;
    assert_eq!(verified.initial()?.review()["request_count"], 0);
    let wrong = |n: usize| {
        let mut p = parallel_grid(n)?;
        if n == 3 {
            p.chains[2].split_control_points[0].mix = 6;
        }
        observation(5 + n as u64, n > 0, p, 0)
    };
    assert!(exercise(make(parallel_grid(0)?)?.authorize(&key)?, wrong).is_err());
    Ok(())
}
