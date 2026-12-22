use super::*;
use wire::StructuralTest::{Collapse, Transfer};

fn extended() -> Result<Fixture> {
    let mut f = proven(true)?;
    let sha = f.cat.target_sha()?;
    for kind in [Collapse, Transfer] {
        f.cat
            .add_parallel_structure_observation(&sha, &digest(b"device"), kind)?;
    }
    Ok(f)
}

#[test]
fn branch_transfer_migrates_defaults_but_never_silently_transfers_a_manual_change() -> Result<()> {
    let f = extended()?;
    let old = Draft::parse(format!("{PARALLEL}  R4C4: {{id: 10}}\n").as_bytes(), &f.cat)?;
    let next = revision(
        &f,
        &old,
        json!({"operation":"move","at":"R4C2","to":"R3C4"}),
    )?;
    let prior = session(&f, &old)?;
    let mut p = Preset::decode(prior.current().working_grid())?;
    p.chains[3].models[1].params[0]
        .param_values
        .fill(ParamValue::from_float(0.0625));
    assert!(
        session(&f, &old)?
            .extend(&next, &f.cat, f.read(3, 7, true, &p.encode_to_vec())?)
            .is_err()
    );
    let mut p = Preset::decode(prior.current().working_grid())?;
    p.chains[2].models[1].params[0]
        .param_values
        .fill(ParamValue::from_float(0.0625));
    let before = p.encode_to_vec();
    let [a, b] = p.chains.get_disjoint_mut([2, 3])?;
    std::mem::swap(&mut a.models[3], &mut b.models[1]);
    let [a, b] = p.bypass.get_disjoint_mut([2, 3])?;
    std::mem::swap(&mut a.columns[3], &mut b.columns[1]);
    let active = replay(
        &f,
        &old,
        &next,
        &before,
        &p.encode_to_vec(),
        wire::catalog_structure::GRID_MOVE,
    )?;
    let state = active.status()?;
    assert_eq!(state["working"]["R3C2"]["controls"][LEVEL], -6.);
    assert_eq!(state["working"]["R3C4"]["controls"][LEVEL], 0.);
    assert!(state["working"]["R4C2"].is_null());
    assert_eq!(state["insertion_defaults"]["R3C4"]["controls"][LEVEL], 0.);
    assert_eq!(state["pending_manual_changes"].as_array().unwrap().len(), 1);
    for to in ["R3C1", "R3C7", "R1C5"] {
        let invalid = revision(&f, &old, json!({"operation":"move","at":"R4C2","to":to}))?;
        assert!(prior.preview_cached(&invalid, &f.cat).is_err());
    }
    Ok(())
}

fn retire(
    f: &Fixture,
    old: &Draft,
    row: usize,
    at: &str,
    expected: &str,
) -> Result<(Session, Draft)> {
    let operation = if row == 2 { "unlink" } else { "collapse" };
    let next = revision(f, old, json!({"operation":operation,"at":at}))?;
    let prior = session(f, old)?;
    let mut p = Preset::decode(prior.current().working_grid())?;
    let mut blank = Preset::decode(f.blank.as_slice())?;
    let mut observations = vec![p.encode_to_vec()];
    p.chains[row].models[1] = blank.chains[row].models.remove(1);
    p.bypass[row].columns[1] = blank.bypass[row].columns.remove(1);
    observations.push(p.encode_to_vec());
    if row == 2 {
        p.chains[0].out_portid = 19;
        observations.push(p.encode_to_vec());
        p.chains[2].in_portid = 0;
        p.chains[2].out_portid = 0;
    } else {
        p.chains[row - 1].split_control_points = vec![Split { split: -1, mix: -1 }];
    }
    observations.push(p.encode_to_vec());
    let count = observations.len() - 1;
    let make = || session(f, old)?.extend(&next, &f.cat, f.read(3, 7, true, &observations[0])?);
    let plan = make()?;
    let r = plan.review();
    assert_eq!(r["routing"], expected);
    assert_eq!(r["previous_routing"], old.route());
    assert_eq!(r["structural_change"]["operation"], operation);
    assert_eq!(r["requires_structure_approval"], true);
    assert_eq!(r["requires_routing_approval"], true);
    assert_eq!(r["request_count"], count);
    assert_eq!(r["max_request_count"], count);
    assert_eq!(r["routing_changes"].as_array().unwrap().len(), count - 1);
    let id = r["preview_id"].as_str().unwrap().to_owned();
    let mut permit = plan.authorize(&id)?;
    let intent = permit.record()?;
    let observe = |i: usize| f.read(4 + i as u64, 7, true, &observations[i]);
    permit.begin(observe(0)?)?;
    for i in 1..=count {
        assert_eq!(permit.request(i as u64)?.0, wire::GRID);
        assert!(
            permit
                .accept(f.read(4 + i as u64, 7, true, &observations[i - 1])?)
                .is_err()
        );
        let mut drift = Preset::decode(observations[i].as_slice())?;
        drift.chains[0].models[0].notify_flag = Some(true);
        assert!(
            permit
                .accept(f.read(4 + i as u64, 7, true, &drift.encode_to_vec())?)
                .is_err()
        );
        permit.accept(observe(i)?)?;
    }
    let receipt = serde_json::to_vec_pretty(&permit.completed_report()?)?;
    let fresh = |i| f.read(i, 7, true, &observations[count]);
    let update = make()?.verify(&f.cat, &intent, &receipt, observe, fresh(10)?)?;
    assert_eq!(update.review()["request_count"], 0);
    let active = update.verify(None, |_| unreachable!(), fresh(11)?)?;
    let state = active.status()?;
    assert!(state["working"][at].is_null());
    assert!(state["insertion_defaults"][at].is_null());
    assert_eq!(active.preview_cached(&next, &f.cat)?["request_count"], 0);
    Ok((active, next))
}

impl Session {
    pub(in crate::qc) fn structural_save_sample(action: &str) -> Result<(Self, Draft, Catalog)> {
        let f = extended()?;
        let (session, next) = match action {
            "transfer" => {
                let old =
                    Draft::parse(format!("{PARALLEL}  R4C4: {{id: 10}}\n").as_bytes(), &f.cat)?;
                let next = revision(
                    &f,
                    &old,
                    json!({"operation":"move","at":"R4C2","to":"R3C4"}),
                )?;
                let prior = session(&f, &old)?;
                let before = prior.current().working_grid();
                let mut grid = Preset::decode(before)?;
                let [a, b] = grid.chains.get_disjoint_mut([2, 3])?;
                std::mem::swap(&mut a.models[3], &mut b.models[1]);
                let [a, b] = grid.bypass.get_disjoint_mut([2, 3])?;
                std::mem::swap(&mut a.columns[3], &mut b.columns[1]);
                (
                    replay(
                        &f,
                        &old,
                        &next,
                        before,
                        &grid.encode_to_vec(),
                        wire::catalog_structure::GRID_MOVE,
                    )?,
                    next,
                )
            }
            "collapse" => retire(&f, &f.draft()?, 3, "R4C2", "linked_serial")?,
            "unlink" => {
                let serial = draft(&f.cat, json!({"R1C1":{"id":10},"R3C2":{"id":37}}))?;
                retire(&f, &serial, 2, "R3C2", "single_row")?
            }
            _ => unreachable!(),
        };
        Ok((session, next, f.cat))
    }
}

#[test]
fn collapse_either_split_and_unlink_use_distinct_ordered_readbacks() -> Result<()> {
    let f = extended()?;
    let old = f.draft()?;
    retire(&f, &old, 3, "R4C2", "linked_serial")?;
    let mut doc = old.doc.clone();
    doc.parallel_r1 = doc.parallel;
    for at in ["R1C2", "R2C2"] {
        doc.blocks.insert(at.into(), doc.blocks["R1C1"].clone());
    }
    let dual = Draft::parse(&serde_json::to_vec(&doc)?, &f.cat)?;
    retire(&f, &dual, 1, "R2C2", "linked_parallel")?;
    let serial = draft(&f.cat, json!({"R1C1":{"id":10},"R3C2":{"id":37}}))?;
    retire(&f, &serial, 2, "R3C2", "single_row")?;
    Ok(())
}

#[test]
fn retirement_needs_exact_evidence_unchanged_lanes_and_an_unassigned_final_block() -> Result<()> {
    let f = proven(true)?;
    let old = f.draft()?;
    let edit = json!({"operation":"collapse","at":"R4C2"});
    let next = revision(&f, &old, edit.clone())?;
    assert!(session(&f, &old)?.preview_cached(&next, &f.cat).is_err());
    let f = extended()?;
    assert!(
        old.revise(&f.cat, MIX, A, None, json!(-5))?
            .chain(&f.cat, &edit)
            .is_err()
    );
    let more = Draft::parse(format!("{PARALLEL}  R4C4: {{id: 10}}\n").as_bytes(), &f.cat)?;
    assert!(more.chain(&f.cat, &edit).is_err());
    assert!(
        old.chain(&f.cat, &json!({"operation":"unlink","at":"R3C2"}))
            .is_err()
    );
    let old_session = session(&f, &old)?;
    for issue in ["manual mixer", "off-grid", "stomp", "splitter"] {
        let mut p = Preset::decode(old_session.current().working_grid())?;
        match issue {
            "manual mixer" => p.chains[2].mixer[0].params[3]
                .param_values
                .fill(ParamValue::from_float(0.75)),
            "off-grid" => f.add(&mut p, 3, 6, 10)?,
            "stomp" => p.chains[3].models[1].params[0].expression = Some(1),
            _ => p.chains[2].splitter[0].params[0]
                .param_values
                .fill(ParamValue::from_float(0.25)),
        }
        assert!(
            session(&f, &old)?
                .extend(&next, &f.cat, f.read(3, 7, true, &p.encode_to_vec())?)
                .is_err(),
            "{issue}"
        );
    }
    Ok(())
}

#[test]
fn stereo_trial_refuses_a_combined_only_plan_or_replay() -> Result<()> {
    let f = Fixture::new()?;
    let source = || f.read(1, 4, false, &f.blank);
    let plan = wire::VerificationPlan::parallel_structure(
        source()?,
        7,
        wire::StructuralTest::Stereo,
        Default::default(),
    )?;
    let approval = |review: &Value| -> Result<String> {
        Ok(digest(&serde_json::to_vec(&(
            review,
            [f.cat.trial_for_schema(10, 8)?],
            source()?.report(true)?,
        ))?))
    };
    let mut legacy = plan.review().clone();
    legacy.as_object_mut().unwrap().remove("plan_id");
    assert_eq!(approval(&legacy)?, plan.review()["plan_id"]);
    legacy["subjects"] = json!({"at":["R3.combined_splitter"],"model":10004,"control":"STEREO","from":"Normal","to":"Split","restore":"Normal"});
    legacy["method"] = json!(
        "On a disconnected split with two active test blocks, switch the combined splitter from Normal to Split then back. Require exactly eight shared selector values to change and every other byte to remain unchanged. Stop on mismatch. Return to the exact clean blank."
    );
    let old_id = approval(&legacy)?;
    assert!(plan.approve(&old_id).is_err());
    legacy["plan_id"] = old_id.into();
    let replay = Catalog::from_target(&f.target)?.with_trials(
        source()?,
        &serde_json::to_vec(&legacy)?,
        b"",
        |_| panic!("old review must fail first"),
    );
    assert!(matches!(replay, Err(e) if e.to_string().contains("review or backup changed")));
    Ok(())
}

#[test]
fn disconnected_stereo_probe_requires_exact_fixed_lane_declarations_and_defaults() -> Result<()> {
    let f = Fixture::new()?;
    let run = |raw: &[u8]| {
        wire::VerificationPlan::parallel_structure(
            f.read(1, 4, false, raw)?,
            7,
            wire::StructuralTest::Stereo,
            Default::default(),
        )
    };
    let plan = run(&f.blank)?;
    assert_eq!(plan.review()["grid_requests"], 5);
    assert_eq!(plan.review()["selection_requests"], 2);
    assert_eq!(plan.review()["working_control_authorized"], false);
    let subjects = &plan.review()["subjects"];
    assert_eq!(subjects["model"], 10004);
    assert_eq!(subjects["index"], 1);
    assert_eq!(
        subjects["required_mirror"],
        json!({"at":"R3.splitter","model":10002,"index":1})
    );
    assert_eq!(subjects["shared_values_per_table"], 8);
    assert_eq!(plan.review()["port_writes"], 0);
    for issue in [
        "stereo",
        "selector assignment",
        "legacy",
        "mixer",
        "sidechain",
        "balance",
    ] {
        let mut grid = Preset::decode(f.blank.as_slice())?;
        let r = &mut grid.chains[2];
        match issue {
            "stereo" => {
                r.combined_splitter[0].params[1].param_values[1] = ParamValue::from_float(1.)
            }
            "selector assignment" => r.combined_splitter[0].params[1].scene_mode = true,
            "legacy" => r.splitter[0].params[1]
                .param_values
                .fill(ParamValue::from_float(1.)),
            "mixer" => r.mixer[0].params[6]
                .param_values
                .fill(ParamValue::from_float(1.)),
            "sidechain" => r.input_control[0].sidechain_source_flag = Some(true),
            _ => r.combined_splitter[0].params[2]
                .param_values
                .fill(ParamValue::from_float(0.2)),
        }
        assert!(run(&grid.encode_to_vec()).is_err(), "{issue}");
    }
    Ok(())
}
