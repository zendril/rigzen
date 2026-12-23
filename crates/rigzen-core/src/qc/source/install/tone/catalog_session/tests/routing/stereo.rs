//! Paired selector receipts are distinct from other structural evidence.
use super::*;
use wire::StructuralTest::Stereo;

const AT: &str = "R3.combined_splitter";
const NORMAL: &str = r#"format: rigzen.tone
version: 1
name: Stereo Trial
parallel: {split: 2, merge: 5}
blocks: {R3C3: {id: 10}, R4C3: {id: 10}}
lanes: {R3.combined_splitter: {STEREO: Normal}}
"#;

fn proven() -> Result<Fixture> {
    let mut f = Fixture::new()?;
    f.cat
        .add_parallel_structure_observation(&f.cat.target_sha()?, &digest(b"device"), Stereo)?;
    Ok(f)
}

impl Session {
    pub(in crate::qc) fn stereo_save_sample(split: bool) -> Result<(Self, Draft, Catalog)> {
        let f = proven()?;
        let (normal, target) = definitions(&f)?;
        let start = || structure::session(&f, &normal);
        if split {
            let session = transition(&f, &normal, &target, true, 10, start()?, start()?)?;
            Ok((session, target, f.cat))
        } else {
            Ok((start()?, normal, f.cat))
        }
    }
}

fn definitions(f: &Fixture) -> Result<(Draft, Draft)> {
    let d = Draft::parse(NORMAL.as_bytes(), &f.cat)?;
    let split = d.revise(&f.cat, AT, "STEREO", None, json!("Split"))?;
    Ok((d, split))
}

fn mirror(raw: &[u8], split: bool) -> Result<Vec<u8>> {
    let mut grid = Preset::decode(raw)?;
    let lane = &mut grid.chains[2];
    for model in [&mut lane.splitter[0], &mut lane.combined_splitter[0]] {
        model.params[1]
            .param_values
            .fill(ParamValue::from_float(f32::from(split)));
    }
    Ok(grid.encode_to_vec())
}

#[test]
fn stereo_draft_is_distinct_from_same_unit_connected_authority() -> Result<()> {
    let f = Fixture::new()?;
    let (normal, split) = definitions(&f)?;
    let discovery = f.cat.tone_models(Some(10004))?;
    assert_eq!(
        discovery["models"][0]["catalog_session"]["same_unit_trial_loaded"],
        false
    );
    assert!(Start::validate_request(&normal, &f.cat).is_err());
    assert!(Start::validate_request(&split, &f.cat).is_err());
    assert!(super::super::super::super::Tone::parse(NORMAL.as_bytes()).is_err());
    let f = proven()?;
    assert!(f.cat.verified_parallel_structural_operations().is_empty());
    assert_eq!(
        f.cat.tone_models(Some(10004))?["models"][0]["catalog_session"]["same_unit_trial_loaded"],
        true
    );
    Start::validate_request(&normal, &f.cat)?;
    assert!(Start::validate_request(&split, &f.cat).is_err());
    let start = Start::new(
        &normal,
        &f.cat,
        f.read(1, 4, false, &f.blank)?,
        f.read(2, 4, false, &f.blank)?,
        7,
    )?;
    assert_eq!(
        start.review()["stereo"]["requires_explicit_normal_start"],
        true
    );
    assert_eq!(start.review()["min_placement_requests"], 5);
    assert_eq!(start.review()["max_settings_requests"], 0);
    let mut wrong = Fixture::new()?;
    wrong.cat = Catalog::from_target(&wrong.target)?;
    wrong.cat.add_parallel_structure_observation(
        &wrong.cat.target_sha()?,
        &digest(b"other"),
        Stereo,
    )?;
    assert!(
        Start::new(
            &normal,
            &wrong.cat,
            f.read(1, 4, false, &f.blank)?,
            f.read(2, 4, false, &f.blank)?,
            7
        )
        .is_err()
    );
    for bad in [
        NORMAL.replace("merge: 5", "merge: 6"),
        NORMAL.replace("R3C3", "R3C2"),
        NORMAL.replace("R4C3", "R4C4"),
        NORMAL.replace("R4C3: {id: 10}", "R4C3: {id: 37}"),
        NORMAL.replace("R4C3: {id: 10}", "R4C3: {id: 10, bypass: true}"),
        NORMAL.replace("STEREO: Normal", "STEREO: 1"),
        NORMAL.replace("STEREO: Normal", "STEREO: {A: Split}"),
        NORMAL.replace("STEREO: Normal", "STEREO: Split, OTHER: 1"),
        NORMAL.replace("STEREO: Normal", "STEREO: Bands"),
        NORMAL.replace(AT, "R3.splitter"),
        NORMAL.replace(AT, "R1.combined_splitter"),
    ] {
        assert!(Draft::parse(bad.as_bytes(), &f.cat).is_err(), "{bad}");
    }
    let offline = rehearse(&f.cat, &normal, &split)?;
    assert_eq!(offline["revision_requests"], 1);
    assert_eq!(offline["repeat_requests"], 0);
    Ok(())
}

fn transition(
    f: &Fixture,
    d: &Draft,
    target: &Draft,
    split: bool,
    t: u64,
    old: Session,
    replica: Session,
) -> Result<Session> {
    let bytes = old.current().working_grid().to_vec();
    let projected = mirror(&bytes, split)?;
    let preview = |s: Session| s.preview(target, &f.cat, f.read(t, 7, true, &bytes)?);
    let update = preview(old)?;
    let r = update.review();
    assert_eq!(r["previous_definition_id"], d.id()?);
    assert_eq!(r["request_count"], 1);
    assert_eq!(r["requires_routing_approval"], true);
    assert_eq!(r["stereo"]["required_mirror"]["model"], 10002);
    assert_eq!(r["changes"][0]["at"], AT);
    let id = r["build_id"].as_str().unwrap().to_owned();
    let mut permit = update.authorize(&id)?;
    let reads = |n: usize| {
        f.read(
            t + 1 + n as u64,
            7,
            true,
            if n == 0 { &bytes } else { &projected },
        )
    };
    let record = permit.record()?;
    permit.begin(reads(0)?)?;
    let (command, packet) = permit.request(7)?;
    assert_eq!(command, wire::GRID);
    let mut expected = vec![
        8, 1, 16, 7, 26, 19, 90, 17, 98, 13, 18, 9, 42, 5, 21, 0, 0, 0, 0, 48, 1, 40, 0, 112, 2,
    ];
    expected[15..19].copy_from_slice(&f32::from(split).to_le_bytes());
    assert_eq!(packet, expected);
    permit.accept(reads(1)?)?;
    let receipt = serde_json::to_vec_pretty(&permit.completed_report()?)?;
    let result = preview(replica)?.verify(
        Some((&record, &receipt)),
        reads,
        f.read(t + 3, 7, true, &projected)?,
    )?;
    assert_eq!(result.preview_cached(target, &f.cat)?["request_count"], 0);
    Ok(result)
}

#[test]
fn stereo_working_replay_verifies_both_tables_repeats_and_returns_to_normal() -> Result<()> {
    let f = proven()?;
    let (normal, split) = definitions(&f)?;
    let start = || structure::session(&f, &normal);
    let applied = || transition(&f, &normal, &split, true, 10, start()?, start()?);
    let active = applied()?;
    independent(&active, &split)?;
    assert_eq!(
        active.status()?["working"][AT]["controls"]["STEREO"],
        "Split"
    );
    assert!(applied()?.into_save(&normal).is_err());
    assert_eq!(
        applied()?.into_save(&split)?.2["checked_route"]["value"],
        "Split"
    );
    let restored = transition(&f, &split, &normal, false, 20, active, applied()?)?;
    assert_eq!(
        restored.current().working_grid(),
        start()?.current().working_grid()
    );
    restored.into_discard(&normal)?;
    Ok(())
}

#[test]
fn stereo_preserves_manual_controls_and_refuses_partial_or_assigned_mirrors() -> Result<()> {
    let f = proven()?;
    let (normal, split) = definitions(&f)?;
    let start = || structure::session(&f, &normal);
    let raw = start()?.current().working_grid().to_vec();
    let manually_split = mirror(&raw, true)?;
    let observe = |data: &[u8]| f.read(10, 7, true, data);
    let pending = start()?.preview(&normal, &f.cat, observe(&manually_split)?)?;
    assert_eq!(pending.review()["request_count"], 0);
    assert_eq!(pending.review()["pending_manual_changes"][0]["at"], AT);
    let adopt = start()?.preview(&split, &f.cat, observe(&manually_split)?)?;
    assert_eq!(adopt.review()["request_count"], 0);
    assert_eq!(adopt.review()["pending_manual_changes"], json!([]));
    let mut edited = Preset::decode(raw.as_slice())?;
    edited.chains[2].mixer[0].params[1]
        .param_values
        .fill(ParamValue::from_float(0.625));
    let edited = edited.encode_to_vec();
    let plan = start()?.preview(&split, &f.cat, observe(&edited)?)?;
    assert_eq!(plan.review()["request_count"], 1);
    assert_eq!(plan.review()["pending_manual_changes"][0]["at"], "R3.mixer");
    assert_eq!(
        plan.review()["expected_working_sha256"],
        digest(&mirror(&edited, true)?)
    );
    for fault in [
        "stale",
        "partial",
        "assigned",
        "unbalanced",
        "wrong route",
        "sidechain",
        "mixer drift",
    ] {
        let mut changed = Preset::decode(manually_split.as_slice())?;
        let row = &mut changed.chains[2];
        match fault {
            "stale" => row.splitter[0].params[1]
                .param_values
                .fill(ParamValue::from_float(0.)),
            "partial" => {
                row.combined_splitter[0].params[1].param_values[7] = ParamValue::from_float(0.)
            }
            "assigned" => row.splitter[0].params[1].scene_mode = true,
            "unbalanced" => {
                row.splitter[0].params[0].param_values[0] = ParamValue::from_float(0.25)
            }
            "wrong route" => row.out_portid = 0,
            "sidechain" => row.input_control[0].sidechain_source_flag = Some(true),
            _ => row.mixer[0].params[1].param_values[1] = ParamValue::from_float(0.6),
        }
        let bad = changed.encode_to_vec();
        assert!(
            start()?.preview(&split, &f.cat, observe(&bad)?).is_err(),
            "{fault}"
        );
        let plan = start()?.preview(&split, &f.cat, observe(&raw)?)?;
        let id = plan.review()["build_id"].as_str().unwrap().to_owned();
        let mut permit = plan.authorize(&id)?;
        permit.begin(f.read(11, 7, true, &raw)?)?;
        permit.request(7)?;
        assert!(
            permit.accept(f.read(12, 7, true, &bad)?).is_err(),
            "{fault}"
        );
        assert!(permit.completed_report().is_err());
    }
    Ok(())
}
