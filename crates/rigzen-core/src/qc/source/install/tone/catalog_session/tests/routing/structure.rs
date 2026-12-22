//! Synthetic placement, independent readback and journal replay on the
//! same routed working grid. All grid addresses are deliberately repeated.
use super::*;
use wire::StructuralTest::{Move, Remove, Replace};

fn proven(parallel: bool) -> Result<Fixture> {
    let mut f = Fixture::new()?;
    let sha = f.cat.target_sha()?;
    for kind in [Move, Remove, Replace] {
        f.cat
            .add_structure_observation(&sha, &digest(b"device"), kind)?;
        if parallel {
            f.cat
                .add_parallel_structure_observation(&sha, &digest(b"device"), kind)?;
        }
    }
    Ok(f)
}

pub(super) fn session(f: &Fixture, draft: &Draft) -> Result<Session> {
    let bound = Binding::new(draft, &f.cat, Purpose::Working)?;
    let bytes = rehearsal::inserted(&bound)?;
    let defaults = bound.inspect(&bytes, true)?;
    let initial = Delta::new(&defaults, &defaults, &defaults, &bound, &bytes, None)?;
    let actual = bound.inspect(&initial.projected, false)?;
    Ok(Session {
        history: History {
            last_structure: None,
            baseline: f.read(1, 4, false, &f.blank)?,
            defaults,
            start_id: digest(b"synthetic start"),
            revision: 1,
        },
        current: f.read(2, 7, true, &initial.projected)?,
        actual,
        bound,
        pending: json!([]),
        manual_revision: None,
    })
}

fn revision(f: &Fixture, draft: &Draft, edit: Value) -> Result<Draft> {
    let report = draft.chain(&f.cat, &edit)?;
    assert_eq!(report["device_writes"], 0);
    Draft::parse(report["yaml"].as_str().unwrap().as_bytes(), &f.cat)
}

fn replay(
    f: &Fixture,
    old: &Draft,
    next: &Draft,
    before: &[u8],
    after: &[u8],
    command: u16,
) -> Result<Session> {
    let make = || session(f, old)?.extend(next, &f.cat, f.read(3, 7, true, before)?);
    let plan = make()?;
    let r = plan.review();
    assert_eq!(r["routing"], old.route());
    assert_eq!(r["routing_changes"], json!([]));
    assert_eq!(r["requires_structure_approval"], true);
    assert_eq!(
        r["requires_routing_approval"],
        r["structural_change"]["across_branches"] == true
    );
    assert_eq!(r["placement_requests"], 1);
    assert_eq!(r["selection_requests"], 0);
    assert!(make()?.authorize("wrong").is_err());
    let approval = r["preview_id"].as_str().unwrap().to_owned();
    let mut permit = plan.authorize(&approval)?;
    let intent = permit.record()?;
    let observe = |i| f.read(4 + i as u64, 7, true, if i == 0 { before } else { after });
    permit.begin(observe(0)?)?;
    assert_eq!(permit.request(1)?.0, command);
    let mut drift = Preset::decode(after)?;
    drift.chains[0].out_portid = 18;
    assert!(
        permit
            .accept(f.read(5, 7, true, &drift.encode_to_vec())?)
            .is_err()
    );
    if old.doc.parallel.is_some() {
        for issue in ["split", "mixer", "other mask", "other model"] {
            let mut drift = Preset::decode(after)?;
            match issue {
                "split" => drift.chains[2].split_control_points[0].mix += 1,
                "mixer" => {
                    drift.chains[2].mixer[0].params[3].param_values[7] =
                        ParamValue::from_float(0.777)
                }
                "other mask" => drift.bypass[0].columns[0].scenes[5].bypass = true,
                _ => drift.chains[0].models[0].notify_flag = Some(true),
            }
            assert!(
                permit
                    .accept(f.read(5, 7, true, &drift.encode_to_vec())?)
                    .is_err(),
                "{issue}"
            );
        }
    }
    permit.accept(observe(1)?)?;
    let receipt = serde_json::to_vec_pretty(&permit.completed_report()?)?;
    let update = make()?.verify(
        &f.cat,
        &intent,
        &receipt,
        observe,
        f.read(6, 7, true, after)?,
    )?;
    assert_eq!(update.review()["request_count"], 0);
    let active = update.verify(None, |_| unreachable!(), f.read(7, 7, true, after)?)?;
    assert_eq!(active.preview_cached(next, &f.cat)?["request_count"], 0);
    Ok(active)
}

#[test]
fn linked_primary_removal_uses_original_vacancy_when_other_primary_is_occupied() -> Result<()> {
    let f = proven(false)?;
    let old = draft(
        &f.cat,
        json!({"R1C2":{"id":37},"R3C2":{"id":37},"R3C4":{"id":10}}),
    )?;
    let next = revision(&f, &old, json!({"operation":"remove","at":"R3C2"}))?;
    let prior = session(&f, &old)?;
    let before = prior.current().working_grid();
    let mut p = Preset::decode(before)?;
    let mut blank = Preset::decode(f.blank.as_slice())?;
    p.chains[2].models[1] = blank.chains[2].models.remove(1);
    p.bypass[2].columns[1] = blank.bypass[2].columns.remove(1);
    let verified = replay(&f, &old, &next, before, &p.encode_to_vec(), wire::GRID)?;
    let state = verified.status()?;
    assert_eq!(state["routing"], "linked_serial");
    assert_eq!(state["working"]["R1C2"]["controls"][LEVEL], 0.);
    assert!(state["insertion_defaults"]["R3C2"].is_null());
    let unlink = draft(&f.cat, json!({"R1C2":{"id":37}}))?;
    let review = verified.preview_cached(&unlink, &f.cat)?;
    assert_eq!(review["structural_change"]["operation"], "unlink");
    assert_eq!(review["requires_routing_approval"], true);
    assert_eq!(review["requires_structure_approval"], true);
    assert_eq!(review["request_count"], 3);
    assert_eq!(review["routing_changes"][0]["row"], 0);
    assert_eq!(review["routing_changes"][1]["row"], 2);
    let changed = unlink.revise(&f.cat, "R1C2", LEVEL, None, json!(-6))?;
    assert!(verified.preview_cached(&changed, &f.cat).is_err());
    Ok(())
}

#[test]
fn lower_branch_move_preserves_same_column_manual_edits_lane_and_scene_tables() -> Result<()> {
    let f = proven(true)?;
    let old = f
        .draft()?
        .revise(&f.cat, MIX, A, Some('B'), json!(-4))?
        .revise(&f.cat, "R3C8", "TONE", Some('B'), json!(8))?;
    let next = revision(
        &f,
        &old,
        json!({"operation":"move","at":"R4C2","to":"R4C6"}),
    )?;
    let prior = session(&f, &old)?;
    let mut p = Preset::decode(prior.current().working_grid())?;
    p.chains[3].models[1].params[0]
        .param_values
        .fill(ParamValue::from_float(0.0625));
    p.chains[2].mixer[0].params[3]
        .param_values
        .fill(ParamValue::from_float(0.75));
    let before = p.encode_to_vec();
    p.chains[3].models.swap(1, 5);
    p.bypass[3].columns.swap(1, 5);
    let active = replay(
        &f,
        &old,
        &next,
        &before,
        &p.encode_to_vec(),
        wire::catalog_structure::GRID_MOVE,
    )?;
    let status = active.status()?;
    assert_eq!(status["branch_b"], json!(["R4C6"]));
    assert_eq!(status["working"]["R4C6"]["controls"][LEVEL], -6.);
    assert_eq!(status["working"]["R3C2"]["controls"][LEVEL], 0.);
    assert_eq!(status["insertion_defaults"]["R4C6"]["controls"][LEVEL], 0.);
    assert_eq!(
        status["pending_manual_changes"].as_array().unwrap().len(),
        2
    );
    assert!(status["working"]["R4C2"].is_null());
    Ok(())
}

#[test]
fn lower_branch_replacement_inherits_only_its_own_new_defaults() -> Result<()> {
    let f = proven(true)?;
    let old = Draft::parse(format!("{PARALLEL}  R4C4: {{id: 10}}\n").as_bytes(), &f.cat)?;
    let next = revision(
        &f,
        &old,
        json!({"operation":"replace","at":"R4C4","block":{"id":37}}),
    )?;
    let prior = session(&f, &old)?;
    let before = prior.current().working_grid();
    let mut p = Preset::decode(before)?;
    f.add(&mut p, 3, 3, 37)?;
    let updated = replay(&f, &old, &next, before, &p.encode_to_vec(), wire::GRID)?;
    let status = updated.status()?;
    assert_eq!(status["insertion_defaults"]["R4C4"]["controls"][LEVEL], 0.);
    assert_eq!(status["working"]["R4C2"]["controls"][LEVEL], 0.);
    Ok(())
}

#[test]
fn a_replacement_cannot_be_the_last_active_block_or_overwrite_a_stomp() -> Result<()> {
    let f = proven(true)?;
    let old = f.draft()?;
    let edit = json!({"operation":"replace","at":"R4C2","block":{"id":10}});
    let next = revision(&f, &old, edit.clone())?;
    let blocked = session(&f, &old)?
        .preview_cached(&next, &f.cat)
        .unwrap_err();
    assert!(blocked.to_string().contains("no active parallel block"));

    let prior = Draft::parse(format!("{PARALLEL}  R4C4: {{id: 10}}\n").as_bytes(), &f.cat)?;
    let next = revision(&f, &prior, edit)?;
    let approved = session(&f, &prior)?;
    let review = approved.preview_cached(&next, &f.cat)?;
    assert_eq!(review["structural_change"]["at"], "R4C2");
    let current = approved.current().working_grid();
    for issue in ["stomp", "legacy", "manual bypass"] {
        let mut grid = Preset::decode(current)?;
        match issue {
            "stomp" => grid.stomp_mode_assignments.push(crate::qc::preset::Stomp {
                row: 3,
                column: 1,
                kind: Some(0),
                ..Default::default()
            }),
            "legacy" => grid
                .legacy_stomp_mode_stomp_data
                .push(crate::qc::preset::LegacyStomp { row: 3, column: 1 }),
            _ => grid.bypass[3].columns[3].scenes.fill(Flag { bypass: true }),
        }
        let observation = || f.read(4, 7, true, &grid.encode_to_vec());
        assert!(
            session(&f, &prior)?
                .extend(&next, &f.cat, observation()?)
                .is_err(),
            "{issue}"
        );
        let plan = session(&f, &prior)?.extend(&next, &f.cat, f.read(3, 7, true, current)?)?;
        let mut permit = plan.authorize(review["preview_id"].as_str().unwrap())?;
        assert!(permit.begin(observation()?).is_err(), "{issue}");
        assert!(permit.request(1).is_err(), "{issue}");
    }
    Ok(())
}

#[test]
fn dual_split_move_keeps_the_exact_bypass_of_an_unassigned_second_row_block() -> Result<()> {
    let f = proven(true)?;
    let mut doc = f.draft()?.doc;
    doc.parallel_r1 = doc.parallel;
    for at in ["R1C2", "R2C2", "R2C3"] {
        doc.blocks.insert(at.into(), doc.blocks["R1C1"].clone());
    }
    doc.blocks.get_mut("R2C3").unwrap().bypass = Some(true.into());
    let old = Draft::parse(&serde_json::to_vec(&doc)?, &f.cat)?;
    let next = revision(
        &f,
        &old,
        json!({"operation":"move","at":"R2C3","to":"R2C5"}),
    )?;
    let prior = session(&f, &old)?;
    let before = prior.current().working_grid();
    let mut p = Preset::decode(before)?;
    p.chains[1].models.swap(2, 4);
    p.bypass[1].columns.swap(2, 4);
    assert!(p.bypass[1].columns[4].scenes.iter().all(|s| s.bypass));
    let moved = replay(
        &f,
        &old,
        &next,
        before,
        &p.encode_to_vec(),
        wire::catalog_structure::GRID_MOVE,
    )?;
    let status = moved.status()?;
    assert_eq!(status["routing"], "linked_dual_parallel");
    assert_eq!(
        status["stages"]["parallel_r1"]["branch_b"],
        json!(["R2C2", "R2C5"])
    );
    assert_eq!(status["stages"]["parallel"]["branch_b"], json!(["R4C2"]));
    Ok(())
}

#[test]
fn edits_need_same_path_explicit_proof_and_surviving_native_masks_on_all_scenes() -> Result<()> {
    let f = proven(false)?;
    let old = f.draft()?;
    let move_lower = json!({"operation":"move","at":"R4C2","to":"R4C4"});
    let proposal = old.chain(&f.cat, &move_lower)?;
    assert_eq!(proposal["verified_structural_operations"], json!([]));
    let next = revision(&f, &old, move_lower)?;
    assert!(session(&f, &old)?.preview_cached(&next, &f.cat).is_err());

    let f = proven(true)?;
    let old = Draft::parse(
        format!("{PARALLEL}  R4C4: {{id: 10}}\n  R3C4: {{id: 10}}\n").as_bytes(),
        &f.cat,
    )?;
    let accepted = session(&f, &old)?;
    for edit in [
        json!({"operation":"move","at":"R4C2","to":"R3C5"}),
        json!({"operation":"move","at":"R3C4","to":"R3C7"}),
        json!({"operation":"move","at":"R3C8","to":"R3C1"}),
    ] {
        let next = revision(&f, &old, edit)?;
        assert!(accepted.preview_cached(&next, &f.cat).is_err());
    }
    let remove = revision(&f, &old, json!({"operation":"remove","at":"R4C2"}))?;
    assert_eq!(
        accepted.preview_cached(&remove, &f.cat)?["request_count"],
        1
    );
    let altered = remove.revise(&f.cat, "R3.parallel", "merge", None, json!(7))?;
    assert!(accepted.preview_cached(&altered, &f.cat).is_err());

    let mut p = Preset::decode(accepted.current().working_grid())?;
    p.bypass[3].columns[3].scenes[7].bypass = true;
    assert!(
        accepted
            .bound
            .check_surviving_branches(&p.encode_to_vec(), Some(Slot::cell(3, 1)))
            .is_err()
    );
    let mut drift = Preset::decode(accepted.current().working_grid())?;
    drift.chains[3].models[1].params[0]
        .param_values
        .fill(ParamValue::from_float(0.0625));
    assert!(
        accepted
            .extend(&remove, &f.cat, f.read(3, 7, true, &drift.encode_to_vec())?)
            .is_err()
    );
    Ok(())
}

mod retirement;
