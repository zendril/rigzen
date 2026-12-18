//! Replay synthetic insertion-only revisions on an already dirty serial row.
use super::*;

mod proposals;
mod restructure;

fn enlarged(cat: &Catalog) -> Result<Draft> {
    draft(
        cat,
        json!({"R1C1":{"id":37},"R1C2":{"id":37},"R1C3":{"id":38}}),
    )
}

fn added(cat: &Catalog, old: f32, new: f32, bypass: bool) -> Result<Vec<u8>> {
    let mut p = Preset::decode(mounted(cat, old, 2)?.as_slice())?;
    p.chains[0].models[1] = synthetic(&cat.trial(37)?);
    p.chains[0].models[1].params[0]
        .param_values
        .fill(ParamValue::from_float(new));
    p.bypass[0].columns[1].scene_mode = Some(false);
    p.bypass[0].columns[1].scenes = vec![Flag { bypass: false }; 8];
    p.bypass[0].columns[2].scenes.fill(Flag { bypass });
    Ok(p.encode_to_vec())
}

fn extension(cat: &Catalog, next: &Draft, old: f32) -> Result<Extension> {
    active(cat, &sound(cat)?)?.extend(next, cat, read(10, 7, true, &mounted(cat, old, 2)?)?)
}

fn inserted(cat: &Catalog, next: &Draft, old: f32, default: f32) -> Result<Update> {
    let plan = extension(cat, next, old)?;
    let id = plan.review()["preview_id"].as_str().unwrap().to_owned();
    let mut permit = plan.authorize(&id)?;
    let before = mounted(cat, old, 2)?;
    let after = added(cat, old, default, false)?;
    let observe = |n| {
        read(
            11 + n as u64,
            7,
            true,
            if n == 0 { &before } else { &after },
        )
    };
    let intent = permit.record()?;
    permit.begin(observe(0)?)?;
    assert_eq!(permit.request(1)?.0, wire::GRID);
    assert_eq!(permit.count(), 1);
    permit.accept(observe(1)?)?;
    let receipt = serde_json::to_vec_pretty(&permit.completed_report()?)?;
    extension(cat, next, old)?.verify(cat, &intent, &receipt, observe, read(13, 7, true, &after)?)
}

#[test]
fn new_cells_use_verified_defaults_and_keep_prior_manual_changes() -> Result<()> {
    let cat = measured("device", 0.25)?;
    let next = enlarged(&cat)?
        .revise(&cat, "R1C2", LEVEL, None, json!(-6))?
        .revise(&cat, "R1C3", "bypass", None, json!(true))?;
    let old = 0.0625;
    let plan = extension(&cat, &next, old)?;
    let review = plan.review();
    assert_eq!(review["placement"], json!([{"at":"R1C2","id":37}]));
    assert_eq!(review["selection_requests"], 0);
    assert_eq!(review["min_request_count"], 2);
    assert_eq!(review["max_request_count"], 3);
    assert_eq!(review["changes"][0]["at"], "R1C3");
    assert_eq!(review["pending_manual_changes"][0]["at"], "R1C1");
    let cached = active(&cat, &sound(&cat)?)?.preview_cached(&next, &cat)?;
    assert!(
        plan.authorize(cached["preview_id"].as_str().unwrap())
            .is_err()
    );

    let settings = || inserted(&cat, &next, old, 0.25);
    let update = settings()?;
    assert_eq!(update.review()["request_count"], 2);
    let build = update.review()["build_id"].as_str().unwrap().to_owned();
    let mut permit = update.authorize(&build)?;
    let intent = permit.record()?;
    let observe = |n| {
        read(
            14 + n as u64,
            7,
            true,
            &added(&cat, old, if n == 0 { 0.25 } else { 0.0625 }, n >= 2)?,
        )
    };
    permit.begin(observe(0)?)?;
    permit.accept(observe(1)?)?;
    permit.accept(observe(2)?)?;
    let receipt = serde_json::to_vec_pretty(&permit.completed_report()?)?;
    let session = settings()?.verify(Some((&intent, &receipt)), observe, observe(3)?)?;
    let status = session.status()?;
    assert_eq!(status["revision"], 2);
    assert_eq!(status["working"]["R1C1"]["controls"][LEVEL], -6.0);
    assert_eq!(status["working"]["R1C2"]["controls"][LEVEL], -6.0);
    assert_eq!(status["working"]["R1C3"]["bypass"], true);
    assert_eq!(status["insertion_defaults"]["R1C1"]["controls"][LEVEL], 0.0);
    assert_eq!(status["insertion_defaults"]["R1C2"]["controls"][LEVEL], 0.0);
    assert_eq!(session.preview_cached(&next, &cat)?["request_count"], 0);
    let adoption = Draft::parse(
        status["manual_revision"]["yaml"]
            .as_str()
            .unwrap()
            .as_bytes(),
        &cat,
    )?;
    assert_eq!(session.preview_cached(&adoption, &cat)?["request_count"], 0);
    assert!(session.into_save(&next).is_err());
    Ok(())
}

#[test]
fn extension_stops_on_unexpected_defaults_collateral_or_missing_readback() -> Result<()> {
    let cat = measured("device", 0.25)?;
    let next = enlarged(&cat)?;
    let plan = || extension(&cat, &next, 0.25);
    let review = plan()?.review().clone();
    let cached = active(&cat, &sound(&cat)?)?.preview_cached(&next, &cat)?;
    assert_eq!(review["preview_id"], cached["preview_id"]);
    assert_eq!(review["max_request_count"], 1);
    let id = review["preview_id"].as_str().unwrap();
    let mut permit = plan()?.authorize(id)?;
    let before = read(11, 7, true, &mounted(&cat, 0.25, 2)?)?;
    permit.begin(before)?;
    assert!(
        permit
            .accept(read(12, 7, true, &added(&cat, 0.25, 0.25, true)?)?)
            .is_err()
    );
    assert!(permit.completed_report().is_err());
    assert!(inserted(&cat, &next, 0.25, 0.125).is_err());
    let after = |n| read(n, 7, true, &added(&cat, 0.25, 0.25, false)?);
    assert!(
        plan()?
            .verify(&cat, b"{}", b"{}", |_| after(12), after(13)?)
            .is_err()
    );
    let update = inserted(&cat, &next, 0.25, 0.25)?;
    assert_eq!(update.review()["request_count"], 0);
    let session = update.verify(None, |_| panic!("unexpected writes"), after(14)?)?;
    assert_eq!(session.preview_cached(&next, &cat)?["request_count"], 0);
    let (baseline, current, status, _) = session.into_save(&next)?;
    assert_eq!((baseline.position(), current.position()), (4, 7));
    assert_eq!(status["saved"], false);
    Ok(())
}

#[test]
fn first_default_mismatch_blocks_advancing_to_a_second_insertion() -> Result<()> {
    let cat = measured("device", 0.25)?;
    let next = draft(
        &cat,
        json!({
            "R1C1":{"id":37},"R1C2":{"id":37},"R1C3":{"id":38},"R1C8":{"id":38}
        }),
    )?;
    let plan = extension(&cat, &next, 0.25)?;
    let id = plan.review()["preview_id"].as_str().unwrap().to_owned();
    let mut permit = plan.authorize(&id)?;
    assert_eq!(permit.count(), 2);
    permit.begin(read(11, 7, true, &mounted(&cat, 0.25, 2)?)?)?;
    let first = permit.request(42)?;
    let wrong = added(&cat, 0.25, 0.125, false)?;
    assert!(permit.accept(read(12, 7, true, &wrong)?).is_err());
    assert_eq!(permit.request(42)?, first);
    assert!(permit.completed_report().is_err());
    Ok(())
}

#[test]
fn rehearsal_adds_two_models_and_tweaks_without_rebuilding_the_row() -> Result<()> {
    let cat = measured("device", 0.25)?;
    let next = draft(
        &cat,
        json!({
            "R1C1":{"id":37},
            "R1C2":{"id":37,"controls":{(LEVEL):-6}},
            "R1C3":{"id":38,"bypass":true},
            "R1C8":{"id":38}
        }),
    )?;
    let report = rehearse(&cat, &sound(&cat)?, &next)?;
    assert_eq!(report["revision_insertions"], 2);
    assert_eq!(report["revision_settings_requests"], 2);
    assert_eq!(report["revision_requests"], 4);
    assert_eq!(report["repeat_requests"], 0);
    assert_eq!(report["device_writes"], 0);
    assert!(rehearse(&cat, &next, &sound(&cat)?).is_err());
    Ok(())
}

#[test]
fn adding_another_scene_assignment_visits_b_even_when_the_old_table_is_unchanged() -> Result<()> {
    use super::scenes::{applied, lead, observation};
    use crate::qc::source::repository::tests::scene_catalog;
    let cat = Catalog::from_target(&scene_catalog())?;
    let base = lead(&cat)?;
    let changes = json!({"operation":"insert","at":"R1C4",
        "block":{"id":10,"controls":{"DISTORTION":{"B":7.5}}}});
    let review = base.chain(&cat, &changes)?;
    let next = Draft::parse(review["yaml"].as_str().unwrap().as_bytes(), &cat)?;
    let run = rehearse(&cat, &base, &next)?;
    assert_eq!(run["revision_requests"], 5);
    assert_eq!(run["repeat_requests"], 0);
    let before = applied(&cat, &base)?.current().working_grid().to_vec();
    let mut grid = Preset::decode(before.as_slice())?;
    let bound = Binding::new(&next, &cat, Purpose::Working)?;
    let mut fresh = Preset::decode(rehearsal::inserted(&bound)?.as_slice())?;
    grid.chains[0].models[3] = fresh.chains[0].models.remove(3);
    grid.bypass[0].columns[3] = fresh.bypass[0].columns.remove(3);
    let after = grid.encode_to_vec();
    let plan = || applied(&cat, &base)?.extend(&next, &cat, observation(20, 'A', &before)?);
    let extension = plan()?;
    assert_eq!(extension.review()["max_request_count"], 5);
    assert_eq!(
        extension.review()["possible_new_scene_visits"],
        json!(["B"])
    );
    let id = extension.review()["preview_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut permit = extension.authorize(&id)?;
    let record = permit.record()?;
    let capture = |i| observation(21 + i as u64, 'A', if i == 0 { &before } else { &after });
    permit.begin(capture(0)?)?;
    permit.accept(capture(1)?)?;
    let receipt = serde_json::to_vec_pretty(&permit.completed_report()?)?;
    let update = plan()?.verify(&cat, &record, &receipt, capture, capture(2)?)?;
    assert_eq!(update.review()["request_count"], 4);
    assert_eq!(update.review()["scene_assignments"][0]["at"], "R1C4");
    assert_eq!(update.review()["scene_selections"], json!(["B", "A"]));
    Ok(())
}

#[test]
fn chain_operations_preserve_the_requested_edit_separately_from_a_bypass_alternative() -> Result<()>
{
    let cat = measured("device", 0.25)?;
    let base = sound(&cat)?;
    let change =
        json!({"operation":"replace","at":"R1C3","block":{"id":37,"controls":{(LEVEL):-6}}});
    let review = base.chain(&cat, &change)?;
    assert_eq!(review["device_write_allowed"], false);
    assert_eq!(review["requires_fresh_preview"], true);
    assert!(review.get("preview_id").is_none());
    let revised = Draft::parse(review["yaml"].as_str().unwrap().as_bytes(), &cat)?;
    assert_eq!(revised.doc.blocks["R1C3"].id, 37);
    assert_eq!(revised.doc.blocks.len(), 2);
    let alternate = &review["alternative"];
    assert_eq!(alternate["operation"], "bypass_and_insert");
    assert_eq!(alternate["at"], "R1C3");
    assert_eq!(alternate["insert_at"], "R1C4");
    assert_eq!(alternate["working_scope_checked"], true);
    let proposal = Draft::parse(alternate["yaml"].as_str().unwrap().as_bytes(), &cat)?;
    assert_eq!(proposal.doc.blocks["R1C3"].id, 38);
    assert_eq!(proposal.doc.blocks["R1C3"].bypass, Some(true.into()));
    assert_eq!(proposal.doc.blocks["R1C4"].id, 37);
    let session = active(&cat, &base)?;
    assert!(session.preview_cached(&revised, &cat).is_err());
    assert_eq!(session.preview_cached(&proposal, &cat)?["insertions"], 1);
    let remove = base.chain(&cat, &json!({"operation":"remove","at":"R1C3"}))?;
    assert_eq!(remove["alternative"]["operation"], "bypass");
    let blocked = draft(
        &cat,
        json!({"R1C2":{"id":37},"R1C3":{"id":38},"R1C4":{"id":37}}),
    )?;
    assert!(blocked.chain(&cat, &change)?.get("alternative").is_none());
    let unsupported = base.chain(&cat, &json!({"operation":"remove","at":"R1C1"}))?;
    assert!(unsupported.get("alternative").is_none());
    for invalid in [
        json!({"operation":"move","at":"R1C1","to":"R1C3"}),
        json!({"operation":"move","at":"R1C1","to":"R1C9"}),
        json!({"operation":"insert","at":"R1C1","block":{"id":38}}),
        json!({"operation":"insert","at":"R1C2","block":{"id":37,"controls":{(LEVEL):1000}}}),
        json!({"operation":"replace","at":"R1C2","block":{"id":37}}),
        json!({"operation":"replace","at":"R1C3","block":{"id":38}}),
        json!({"operation":"remove","at":"R1C3","to":"R1C2"}),
        json!({"operation":"remove","at":"R1C3","approve":"yes"}),
    ] {
        assert!(base.chain(&cat, &invalid).is_err());
    }
    assert!(Draft::parse_chain_edit(br#"{"at":"R1C1","at":"R1C2","operation":"remove"}"#).is_err());
    Ok(())
}

#[test]
fn analyze_move_requires_exact_bytes_unassigned_cells_and_same_dirty_position() -> Result<()> {
    let cat = measured("device", 0.25)?;
    let base = sound(&cat)?;
    let change = json!({"operation":"move","at":"R1C1","to":"R1C2"});
    let initial = mounted(&cat, 0.0625, 2)?;
    let before = read(20, 7, true, &initial)?;
    let mut moved = Preset::decode(initial.as_slice())?;
    moved.chains[0].models.swap(0, 1);
    moved.bypass[0].columns.swap(0, 1);
    let after = moved.encode_to_vec();
    let check = |sample: &VacantGrid| base.analyze_chain(&cat, &change, &before, sample);
    let report = check(&read(21, 7, true, &after)?)?;
    assert_eq!(report["observations"]["matches"], true);
    assert_eq!(report["observations"]["native_command_identified"], false);
    assert_eq!(report["device_write_allowed"], false);
    for sample in [
        read(20, 7, true, &after)?,
        read(21, 6, true, &after)?,
        read(21, 7, false, &after)?,
        read(21, 7, true, &initial)?,
    ] {
        assert!(check(&sample).is_err());
    }
    for bad in 0..6 {
        let mut wrong = Preset::decode(after.as_slice())?;
        match bad {
            0 => wrong.chains[0].models[1].params[0]
                .param_values
                .fill(ParamValue::from_float(0.25)),
            1 => wrong.chains[0].models[2].params[0].param_values[0] = ParamValue::from_float(0.25),
            2 => wrong.chains[1].out_portid = 19,
            3 => wrong.chains[0].models[1].sidechain_source_flag = Some(true),
            4 => wrong.bypass[0].columns[1].scene_mode = Some(true),
            _ => wrong.chains[0].models[0].params.push(Default::default()),
        }
        assert!(check(&read(21, 7, true, &wrong.encode_to_vec())?).is_err());
    }
    Ok(())
}

#[test]
fn offline_pair_checks_removal_insertion_and_replacement_but_does_not_authorize_them() -> Result<()>
{
    let cat = measured("device", 0.25)?;
    let base = sound(&cat)?;
    let one = draft(&cat, json!({"R1C1":{"id":37}}))?;
    let blank_cell = mounted(&cat, 0.25, 1)?;
    let original = mounted(&cat, 0.25, 2)?;
    let remove = json!({"operation":"remove","at":"R1C3"});
    let insert = json!({"operation":"insert","at":"R1C3","block":{"id":38}});
    let first = read(14, 7, true, &original)?;
    let second = read(15, 7, true, &blank_cell)?;
    let third = read(16, 7, true, &original)?;
    base.analyze_chain(&cat, &remove, &first, &second)?;
    one.analyze_chain(&cat, &insert, &second, &third)?;
    let replace = json!({"operation":"replace","at":"R1C3","block":{"id":37}});
    let mut replacement = Preset::decode(original.as_slice())?;
    replacement.chains[0].models[2] = synthetic(&cat.trial(37)?);
    let mut check = |value| {
        replacement.chains[0].models[2].params[0]
            .param_values
            .fill(ParamValue::from_float(value));
        base.analyze_chain(
            &cat,
            &replace,
            &first,
            &read(16, 7, true, &replacement.encode_to_vec())?,
        )
    };
    assert_eq!(check(0.25)?["observations"]["device_write_allowed"], false);
    assert!(check(0.125).is_err());
    Ok(())
}

#[test]
fn blocked_changes_reject_the_entire_placement_before_any_writes() -> Result<()> {
    let cat = measured("device", 0.25)?;
    let base = sound(&cat)?;
    let original = || active(&cat, &base);
    let next = enlarged(&cat)?.revise(&cat, "R1C1", LEVEL, None, json!(6))?;
    let cached = original()?.preview_cached(&next, &cat)?;
    let actual = read(10, 7, true, &mounted(&cat, 0.0625, 2)?)?;
    let conflict = original()?.extend(&next, &cat, actual)?;
    assert_eq!(conflict.review()["can_apply"], false);
    assert_eq!(conflict.review()["request_count"], 0);
    assert_eq!(conflict.review()["conflicts"][0]["before"], -6.0);
    assert_ne!(conflict.review()["preview_id"], cached["preview_id"]);
    let id = conflict.review()["preview_id"].as_str().unwrap().to_owned();
    assert!(conflict.authorize(&id).is_err());
    for blocks in [
        json!({"R1C1":{"id":37}}),
        json!({"R1C2":{"id":37},"R1C3":{"id":38}}),
        json!({"R1C1":{"id":38},"R1C2":{"id":37},"R1C3":{"id":38}}),
    ] {
        assert!(
            original()?
                .preview_cached(&draft(&cat, blocks)?, &cat)
                .is_err()
        );
    }
    Ok(())
}
