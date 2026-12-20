use super::*;

const FIRST: &str = r#"format: rigzen.tone
version: 1
name: Test
parallel_r1: {split: 2, merge: 5}
blocks:
  R1C2: {id: 10}
  R2C2: {id: 10}
  R1C6: {id: 10}
"#;

fn both(cat: &Catalog) -> Result<Draft> {
    let second = r#"  R3C2: {id: 10}
  R4C2: {id: 10}
  R3C6: {id: 10}
parallel: {split: 2, merge: 5}
"#;
    Draft::parse(format!("{FIRST}{second}").as_bytes(), cat)
}

#[test]
fn independently_place_link_and_revise_both_pairs_of_rows() -> Result<()> {
    let f = Fixture::new()?;
    let c = &f.cat;
    let single = Draft::parse(FIRST.as_bytes(), c)?;
    assert!(single.reviewed_definition().is_err());
    assert!(single.isolated_settings().is_err());
    let s = Start::new(
        &single,
        c,
        f.read(1, 4, false, &f.blank)?,
        f.read(2, 4, false, &f.blank)?,
        7,
    )?;
    assert_eq!(s.review()["routing"], "parallel");
    assert_eq!(s.review()["min_placement_requests"], 4);
    assert_eq!(s.review()["max_placement_requests"], 5);
    assert_eq!(s.review()["routing_changes"][0]["row"], 0);
    assert_eq!(s.review()["branch_b"], json!(["R2C2"]));
    let linked = Draft::parse(format!("{FIRST}  R3C2: {{id: 10}}\n").as_bytes(), c)?;
    let trace = linked.check()?;
    assert_eq!(trace["routing"], "parallel_linked");
    assert_eq!(trace["common_output"], json!(["R1C6", "R3C2"]));
    assert_eq!(
        rehearse(c, &single, &linked)?["revision_routing_requests"],
        2
    );
    let dual = both(c)?;
    let trace = dual.check()?;
    assert_eq!(trace["routing"], "linked_dual_parallel");
    assert_eq!(trace["stages"]["parallel_r1"]["branch_b"], json!(["R2C2"]));
    assert_eq!(
        trace["stages"]["parallel"]["common_output"],
        json!(["R3C6"])
    );
    let review = rehearse(c, &single, &dual)?;
    assert_eq!(review["initial_routing_requests"], 1);
    assert_eq!(review["revision_routing_requests"], 3);
    assert_eq!(review["revision_insertions"], 3);
    assert_eq!(review["repeat_requests"], 0);
    let bound = Binding::new(&dual, c, Purpose::Working)?;
    assert_eq!(
        bound
            .insertions(None)
            .into_iter()
            .map(binding::at)
            .collect::<Vec<_>>(),
        ["R1C2", "R2C2", "R1C6", "R3C2", "R4C2", "R3C6"]
    );
    let shifted = dual
        .revise(c, "R1.parallel", "merge", None, json!(6))?
        .revise(c, "R3.parallel", "merge", None, json!(6))?;
    let checked = Draft::parse(shifted.yaml()?.as_bytes(), c)?;
    assert_eq!(checked.id()?, shifted.id()?);
    let trace = checked.check()?;
    assert_eq!(
        trace["stages"]["parallel_r1"]["branch_a"],
        json!(["R1C2", "R1C6"])
    );
    assert_eq!(
        trace["stages"]["parallel"]["branch_a"],
        json!(["R3C2", "R3C6"])
    );
    let moved = rehearse(c, &dual, &checked)?;
    assert_eq!(moved["revision_requests"], 2);
    assert_eq!(moved["revision_insertions"], 0);
    assert_eq!(moved["revision_routing_requests"], 2);
    assert_eq!(moved["repeat_requests"], 0);
    let first_mix = checked.revise(c, "R1.mixer", B, None, json!(-8))?;
    assert_eq!(rehearse(c, &checked, &first_mix)?["revision_requests"], 1);
    let scenes = first_mix
        .revise(c, "R1.mixer", A, Some('B'), json!(-4))?
        .revise(c, MIX, A, Some('B'), json!(-7))?;
    let report = rehearse(c, &first_mix, &scenes)?;
    assert_eq!(report["revision_requests"], 6);
    assert_eq!(report["repeat_requests"], 0);
    assert_eq!(
        rehearse(
            c,
            &scenes,
            &scenes.revise(c, "R1.parallel", "merge", None, json!(7))?
        )?["revision_requests"],
        1
    );
    Ok(())
}

#[test]
fn each_mixer_request_and_readback_identifies_only_the_approved_row() -> Result<()> {
    use crate::qc::edit::{fields, messages, number};
    let f = Fixture::new()?;
    let c = &f.cat;
    let d = both(c)?;
    let original = Binding::new(&d, c, Purpose::Working)?;
    let before = rehearsal::inserted(&original)?;
    let defaults = original.inspect(&before, true)?;
    for (row, at) in [(0, "R1.mixer"), (2, MIX)] {
        let revised = d.revise(c, at, B, None, json!(-8))?;
        let next = original.continuation(&revised, c, Purpose::Working)?;
        let delta = Delta::new(&defaults, &defaults, &defaults, &next, &before, None)?;
        assert_eq!(delta.steps.len(), 1);
        let step = &delta.steps[0];
        let (command, body) = step.request(&next, 3, 0)?;
        assert_eq!(command, wire::GRID);
        let root = fields(&body, 0..body.len())?;
        let target = fields(&body, messages(&root, 3)?[0].clone())?;
        let lane = fields(&body, messages(&target, 11)?[0].clone())?;
        assert!(lane.iter().any(|f| f.tag == 14));
        assert_eq!(number(&body, &lane, 14)?, row as u64);
        assert_eq!(messages(&lane, 8)?.len(), 1);
        for physical in [0, 2] {
            let mut returned = Preset::decode(before.as_slice())?;
            returned.chains[physical].mixer[0].params[2]
                .param_values
                .fill(ParamValue::from_float(32.0 / 52.0));
            let bytes = returned.encode_to_vec();
            assert_eq!(
                step.compare(&next, &before, &bytes).is_ok(),
                physical == row
            );
        }
    }
    Ok(())
}

#[test]
fn moving_a_merge_requires_an_exact_predecessor_and_preserves_manual_mixer_edits() -> Result<()> {
    let f = Fixture::new()?;
    let c = &f.cat;
    let base = f.draft()?;
    let moved = base.revise(c, "R3.parallel", "merge", None, json!(8))?;
    let active = f.active()?;
    let cached = active.preview_cached(&moved, c)?;
    let mut p = Preset::decode(active.current().working_grid())?;
    p.chains[2].mixer[0].params[3]
        .param_values
        .fill(ParamValue::from_float(0.75));
    let fresh = p.encode_to_vec();
    let plan = |d: &Draft| f.active()?.extend(d, c, f.read(16, 7, true, &fresh)?);
    let conflict = plan(&moved.revise(c, MIX, "PAN B", None, json!(2))?)?;
    assert_eq!(conflict.review()["request_count"], 0);
    assert_eq!(conflict.review()["conflicts"][0]["at"], MIX);
    let blocked_id = conflict.review()["preview_id"].as_str().unwrap().to_owned();
    assert!(conflict.authorize(&blocked_id).is_err());
    assert!(
        plan(&moved)?
            .authorize(cached["preview_id"].as_str().unwrap())
            .is_err()
    );
    let ext = plan(&moved)?;
    let review = ext.review();
    assert_eq!(review["insertions"], 0);
    assert_eq!(review["request_count"], 1);
    assert_eq!(review["request_count_scope"], "routing_only");
    assert_eq!(review["max_request_count"], 1);
    assert_eq!(review["requires_routing_approval"], true);
    assert_eq!(review["previous_parallel"]["merge"], 6);
    assert_eq!(review["routing_changes"][0]["points"]["mix"], 7);
    assert_eq!(review["pending_manual_changes"][0]["at"], MIX);
    let id = review["preview_id"].as_str().unwrap().to_owned();
    let mut permit = ext.authorize(&id)?;
    let intent = permit.record()?;
    permit.begin(f.read(17, 7, true, &fresh)?)?;
    assert_eq!(permit.request(1)?.0, wire::GRID);
    for issue in [
        "wrong endpoint",
        "wrong row",
        "changed other mixer",
        "changed same mixer",
    ] {
        let mut wrong = Preset::decode(fresh.as_slice())?;
        wrong.chains[2].split_control_points[0].mix = 7;
        match issue {
            "wrong endpoint" => wrong.chains[2].split_control_points[0].mix = 6,
            "wrong row" => wrong.chains[0].split_control_points[0].mix = 7,
            other => wrong.chains[if other == "changed other mixer" { 0 } else { 2 }].mixer[0]
                .params[3]
                .param_values
                .fill(ParamValue::from_float(0.4)),
        }
        assert!(
            permit
                .accept(f.read(18, 7, true, &wrong.encode_to_vec())?)
                .is_err(),
            "{issue}"
        );
    }
    p.chains[2].split_control_points[0].mix = 7;
    let final_grid = p.encode_to_vec();
    let read = |i: usize| {
        f.read(
            17 + i as u64,
            7,
            true,
            if i == 0 { &fresh } else { &final_grid },
        )
    };
    permit.accept(read(1)?)?;
    let receipt = serde_json::to_vec_pretty(&permit.completed_report()?)?;
    assert!(
        plan(&moved)?
            .verify(c, &intent, &receipt, read, f.read(19, 7, true, &fresh)?)
            .is_err()
    );
    let settings = plan(&moved)?.verify(
        c,
        &intent,
        &receipt,
        read,
        f.read(19, 7, true, &final_grid)?,
    )?;
    assert_eq!(settings.review()["request_count"], 0);
    let accepted = Draft::parse(
        settings.review()["manual_revision"]["yaml"]
            .as_str()
            .unwrap()
            .as_bytes(),
        c,
    )?;
    let working = settings.verify(None, |_| unreachable!(), f.read(20, 7, true, &final_grid)?)?;
    assert_eq!(working.preview_cached(&moved, c)?["request_count"], 0);
    assert_eq!(working.preview_cached(&accepted, c)?["request_count"], 0);
    assert_eq!(working.preview_cached(&base, c)?["request_count"], 1);
    assert!(working.into_save(&moved).is_err());
    Ok(())
}

#[test]
fn reject_invalid_endpoints_missing_mixer_and_inactive_branches_before_placement() -> Result<()> {
    let f = Fixture::new()?;
    let c = &f.cat;
    let first = Draft::parse(FIRST.as_bytes(), c)?;
    let dual = both(c)?;
    for bad in [
        FIRST.replace("split: 2", "split: 1"),
        FIRST.replace("merge: 5", "merge: 2"),
        FIRST.replace("R2C2", "R2C6"),
        FIRST.replace("R2C2: {id: 10}", "R2C2: {id: 10, bypass: {H: true}}"),
        format!("{FIRST}lanes: {{R3.mixer: {{PAN A: 5}}}}"),
    ] {
        assert!(Draft::parse(bad.as_bytes(), c).is_err(), "{bad}");
    }
    for (at, key, scene, n) in [
        ("R1.parallel", "split", None, 3),
        ("R3.parallel", "merge", None, 7),
        ("R1.parallel", "merge", Some('C'), 7),
    ] {
        assert!(first.revise(c, at, key, scene, json!(n)).is_err());
    }
    assert!(rehearse(c, &dual, &first).is_err());
    let bound = Binding::new(&dual, c, Purpose::Working)?;
    for row in [1, 3] {
        let bad = Action::Split {
            row,
            points: Split { split: 1, mix: 5 },
        };
        assert!(bad.request(1, 'A').is_err());
    }
    for issue in [
        "missing mixer",
        "bypass",
        "unrecognized split",
        "unresolved follow input",
        "sidechain source",
        "wrong balance",
    ] {
        let mut p = Preset::decode(f.blank.as_slice())?;
        let lane = &mut p.chains[0];
        match issue {
            "missing mixer" => lane.mixer.clear(),
            "bypass" => lane.mix_bypass[1].bypass = true,
            "unrecognized split" => lane.split_control_points[0].mix = 5,
            "unresolved follow input" => {
                p.side_chain_follow_exists = Some(true);
                lane.input_control[0].sidechain_source_flag = None;
            }
            "sidechain source" => lane.input_control[0].sidechain_source_flag = Some(true),
            _ => lane.combined_splitter[0].params[2]
                .param_values
                .fill(ParamValue::from_float(0.9)),
        }
        assert!(bound.routes(&p.encode_to_vec(), None).is_err(), "{issue}");
    }
    Ok(())
}

#[test]
fn follow_bit_requires_explicitly_inactive_cells_and_inputs() -> Result<()> {
    let f = Fixture::new()?;
    let draft = both(&f.cat)?;
    let bound = Binding::new(&draft, &f.cat, Purpose::Working)?;
    let mut p = Preset::decode(f.blank.as_slice())?;
    p.side_chain_follow_exists = Some(true);
    for lane in &mut p.chains {
        lane.input_control[0].sidechain_source_flag = Some(false);
        for cell in &mut lane.models {
            cell.sidechain_source_flag = Some(false);
            cell.sidechain_sink_flag = Some(false);
        }
    }
    let clean = p.encode_to_vec();
    assert!(!bound.routes(&clean, None)?.is_empty());
    for flag in [None, Some(true)] {
        for row in 0..4 {
            let mut grid = Preset::decode(clean.as_slice())?;
            grid.chains[row].models[7].sidechain_sink_flag = flag;
            assert!(bound.routes(&grid.encode_to_vec(), None).is_err());
            let mut grid = Preset::decode(clean.as_slice())?;
            grid.chains[row].input_control[0].sidechain_source_flag = flag;
            assert!(bound.routes(&grid.encode_to_vec(), None).is_err());
        }
    }
    Ok(())
}
