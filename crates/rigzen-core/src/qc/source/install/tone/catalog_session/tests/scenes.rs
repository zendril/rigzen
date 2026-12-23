use super::*;
use crate::qc::source::repository::tests::scene_catalog;
use crate::source::Adjustment;

mod bypass;
mod switches;

const KNOB: &str = "DISTORTION";

#[test]
fn a_generated_switch_requires_a_replayed_scene_trial_and_shared_switch_evidence() -> Result<()> {
    use crate::qc::source::repository::tests::{extended_catalog, independent_switch_catalog};
    let gated = Catalog::from_target(&extended_catalog())?;
    assert!(gated.standalone_switches(37)?.is_empty());
    let mut cat = Catalog::from_target(&independent_switch_catalog())?;
    let keys = cat.standalone_switches(37)?;
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].key, "Warm");
    let settings = |c: &Catalog| {
        draft(
            c,
            json!({"R1C1":{"id":37,"controls":{"Warm":{"A":false,"H":true}}}}),
        )
    };
    let base = draft(&cat, json!({"R1C1":{"id":37}}))?;
    assert!(settings(&cat).is_err());
    let sha = cat.target_sha()?;
    let unit = digest(b"device");
    cat.record_scene_trial(&sha, &unit, 37, 0)?;
    let scoped = settings(&cat)?;
    assert!(Binding::new(&scoped, &cat, Purpose::Working).is_err());
    let mut measurement = Measurement::default();
    measurement.settings.insert(
        "Warm".into(),
        json!({"index":0,"insertion_normalized":0.0,"tested_display":true,"tested_normalized":1.0}),
    );
    cat.add_observations(&sha, &unit, [(37, measurement)].into())?;
    let info = &cat.tone_models(Some(37))?["models"][0]["catalog_session"];
    assert_eq!(info["scene_numeric_keys"], json!([]));
    assert_eq!(info["scene_switch_keys"], json!(["Warm"]));
    assert!(Binding::new(&scoped, &cat, Purpose::Working).is_ok());
    assert_eq!(rehearse(&cat, &base, &scoped)?["repeat_requests"], 0);
    assert!(
        scoped
            .revise(&cat, "R1C1", "Warm", Some('A'), json!(0.25))
            .is_err()
    );
    Ok(())
}

#[test]
fn catalog_scene_needs_both_measurements_on_the_same_unit() -> Result<()> {
    let mut c = measured("device", 0.25)?;
    let start = sound(&c)?;
    let revise = |book: &Catalog| start.revise(book, "R1C1", LEVEL, Some('B'), json!(3.0));
    assert!(revise(&c).is_err());
    let sha = c.target_sha()?;
    assert!(
        c.record_scene_trial(&sha, &digest(b"other"), 37, 0)
            .is_err()
    );
    assert!(revise(&c).is_err());
    c.record_scene_trial(&sha, &digest(b"device"), 37, 0)?;
    let scoped = revise(&c)?;
    let models = c.tone_models(Some(37))?;
    assert_eq!(
        models["models"][0]["catalog_session"]["scene_numeric_keys"],
        json!([LEVEL])
    );
    let result = rehearse(&c, &start, &scoped)?;
    assert_eq!(result["revision_requests"], 4);
    assert_eq!(result["repeat_requests"], 0);
    assert_eq!(
        Draft::parse(scoped.yaml()?.as_bytes(), &c)?.id()?,
        scoped.id()?
    );
    assert!(
        scoped
            .revise(&c, "R1C1", LEVEL, Some('C'), json!(15))
            .is_err()
    );
    assert!(
        scoped
            .revise(&c, "R1C1", LEVEL, Some('Q'), json!(1))
            .is_err()
    );
    assert!(Draft::parse(scoped.yaml()?.as_bytes(), &measured("device", 0.25)?).is_err());
    Ok(())
}

fn drive(catalog: &Catalog) -> Result<Draft> {
    draft(catalog, json!({"R1C2":{"id":10}}))
}

pub(super) fn lead(catalog: &Catalog) -> Result<Draft> {
    drive(catalog)?
        .revise(catalog, "R1C2", KNOB, Some('B'), json!(7.5))?
        .revise(catalog, "R1C2", "bypass", Some('B'), json!(true))?
        .revise(catalog, "scenes", "label", Some('B'), json!("Lead"))
}

#[test]
fn copy_preserves_names_and_shared_controls_and_accepts_a_refinement() -> Result<()> {
    let c = Catalog::from_target(&scene_catalog())?;
    let start = lead(&c)?.revise(&c, "R1C2", "LEVEL", None, json!(4))?;
    let edit = |at: &str, control: &str, value: Value| Adjustment {
        at: at.into(),
        control: control.into(),
        scene: Some('H'),
        value,
    };
    let copied = start.revise_many(
        &c,
        &[
            edit("R1C2", KNOB, json!(8)),
            edit("scenes", "copy", json!("B")),
            edit("scenes", "label", json!("Outro")),
        ],
    )?;
    let block = &copied.doc.blocks["R1C2"];
    assert_eq!(
        block.controls["LEVEL"],
        start.doc.blocks["R1C2"].controls["LEVEL"]
    );
    assert_eq!(block.controls[KNOB]["B"], 7.5);
    assert_eq!(block.controls[KNOB]["H"].as_f64(), Some(8.));
    assert_eq!(block.bypass, Some(json!({"B":true,"H":true})));
    assert_eq!(copied.doc.scenes[&'B'], "Lead");
    assert_eq!(copied.doc.scenes[&'H'], "Outro");
    assert_eq!(
        Draft::parse(copied.yaml()?.as_bytes(), &c)?.id()?,
        copied.id()?
    );
    let inherit = copied.revise(&c, "scenes", "copy", Some('H'), json!("A"))?;
    assert_eq!(
        inherit.doc.blocks["R1C2"].controls,
        start.doc.blocks["R1C2"].controls
    );
    assert_eq!(
        inherit.doc.blocks["R1C2"].bypass,
        start.doc.blocks["R1C2"].bypass
    );
    assert_eq!(inherit.doc.scenes, copied.doc.scenes);
    assert!(copied.isolated_settings().is_err());
    for (action, scene, value) in [
        ("copy", Some('A'), json!("A")),
        ("copy", Some('I'), json!("A")),
        ("copy", Some('H'), json!("Q")),
        ("copy", None, json!("A")),
        ("label", Some('H'), json!("a\nb")),
        ("label", Some('H'), json!("x".repeat(33))),
        ("label", Some('H'), json!(false)),
        ("delete", Some('A'), json!("B")),
    ] {
        assert!(copied.revise(&c, "scenes", action, scene, value).is_err());
    }
    for action in ["copy", "label"] {
        assert!(
            copied
                .revise_many(
                    &c,
                    &[
                        edit("scenes", action, json!("A")),
                        edit("scenes", action, json!("B"))
                    ]
                )
                .is_err()
        );
    }
    Ok(())
}

#[test]
fn sparse_rehearsal_promotes_only_once_and_groups_each_visit() -> Result<()> {
    let c = Catalog::from_target(&scene_catalog())?;
    let detail = c.tone_models(Some(10))?;
    let scope = &detail["models"][0]["catalog_session"];
    assert_eq!(scope["scene_bypass"], true);
    assert_eq!(
        scope["scene_numeric_keys"],
        json!(["DISTORTION", "LEVEL", "TONE"])
    );
    let start = lead(&c)?;
    let copy = start.revise(&c, "scenes", "copy", Some('H'), json!("B"))?;
    let r = rehearse(&c, &start, &copy)?;
    // Two assignments, a label, two value changes and a round trip to B.
    assert_eq!(r["initial_requests"], 7);
    assert_eq!(r["revision_requests"], 4);
    assert_eq!(r["repeat_requests"], 0);
    let first = Binding::new(&start, &c, Purpose::Working)?;
    assert_eq!(first.max_settings_requests(), 7);
    let shared = drive(&c)?.revise(&c, "R1C2", KNOB, None, json!(3))?;
    let scoped = shared.revise(&c, "R1C2", KNOB, Some('D'), json!(6))?;
    let r = rehearse(&c, &shared, &scoped)?;
    assert_eq!(r["initial_requests"], 1);
    assert_eq!(r["revision_requests"], 4);
    assert_eq!(r["repeat_requests"], 0);
    assert!(rehearse(&c, &scoped, &shared).is_err());
    Ok(())
}

#[test]
fn inherited_copy_can_restore_the_last_override_without_unassigning() -> Result<()> {
    let c = Catalog::from_target(&scene_catalog())?;
    let first = lead(&c)?;
    let inherited = first.revise(&c, "scenes", "copy", Some('B'), json!("A"))?;
    assert_eq!(inherited.doc.scenes, first.doc.scenes);
    assert_eq!(inherited.doc.blocks["R1C2"].controls[KNOB], json!({}));
    assert_eq!(inherited.doc.blocks["R1C2"].bypass, Some(json!({})));
    assert_eq!(
        Draft::parse(inherited.yaml()?.as_bytes(), &c)?.id()?,
        inherited.id()?
    );
    assert!(inherited.reviewed_definition().is_err());
    let report = rehearse(&c, &first, &inherited)?;
    assert_eq!(report["revision_requests"], 4);
    assert_eq!(report["repeat_requests"], 0);
    let inherit = json!({"inherit":true});
    let explicit = first
        .revise(&c, "R1C2", "bypass", Some('B'), inherit.clone())?
        .revise(&c, "R1C2", KNOB, Some('B'), inherit.clone())?;
    assert_eq!(explicit.id()?, inherited.id()?);
    let unnamed = explicit.revise(&c, "scenes", "label", Some('B'), inherit.clone())?;
    assert!(unnamed.doc.scenes.is_empty());
    assert!(
        unnamed
            .revise(&c, "scenes", "label", Some('B'), inherit)
            .is_err()
    );
    let explicitly_blank = unnamed.revise(&c, "scenes", "label", Some('B'), json!(""))?;
    assert_ne!(explicitly_blank.id()?, unnamed.id()?);
    assert_eq!(rehearse(&c, &inherited, &unnamed)?["revision_requests"], 1);
    let mut grid = crate::tone::DraftGrid::default();
    grid.apply(&inherited, None)?;
    let preview = grid.preview(&unnamed)?;
    assert_eq!(preview["change_count"], 1);
    assert_eq!(
        preview["changes"][0],
        json!({"at":"scenes","control":"label","scene":"B","before":"Lead","after":null})
    );
    assert!(draft(&c, json!({"R1C2":{"id":10,"controls":{"unknown":{}}}})).is_err());
    let other = measured("device", 0.25)?;
    assert!(
        draft(
            &other,
            json!({"R1C2":{"id":37,"controls":{"Level (dB)":{}}}})
        )
        .is_err()
    );
    assert!(draft(&other, json!({"R1C2":{"id":38,"bypass":{}}})).is_err());
    Ok(())
}

#[test]
fn a_name_changes_without_a_scene_switch_or_model_assignment() -> Result<()> {
    let c = measured("device", 0.25)?;
    let base = sound(&c)?;
    let named = base.revise(&c, "scenes", "label", Some('G'), json!("Chorus"))?;
    assert_eq!(named.check()?["scenes"], json!({"G":"Chorus"}));
    let session = active(&c, &base)?;
    let plan = session.preview(&named, &c, read(10, 7, true, &mounted(&c, 0.25, 2)?)?)?;
    assert_eq!(plan.review()["request_count"], 1);
    assert_eq!(plan.review()["scene_assignments"], json!([]));
    assert_eq!(plan.review()["scene_selections"], json!([]));
    assert_eq!(plan.review()["changes"][0]["inherits"], false);
    let id = plan.review()["build_id"].as_str().unwrap().to_owned();
    let mut permit = plan.authorize(&id)?;
    permit.begin(read(11, 7, true, &mounted(&c, 0.25, 2)?)?)?;
    assert_eq!(permit.request(1)?.0, wire::SCENE_LABEL);
    assert_eq!(permit.next_scene()?, 'A');
    let mut grid = Preset::decode(mounted(&c, 0.25, 2)?.as_slice())?;
    grid.scene_labels[6] = "Chorus".into();
    permit.accept(read(12, 7, true, &grid.encode_to_vec())?)?;
    permit.completed_report()?;
    Ok(())
}

#[test]
fn only_changed_scenes_are_visited_and_assignments_require_exact_shapes() -> Result<()> {
    let c = Catalog::from_target(&scene_catalog())?;
    let mut all = drive(&c)?;
    for scene in SCENES {
        all = all
            .revise(&c, "R1C2", KNOB, Some(scene), json!(7.0))?
            .revise(&c, "R1C2", "bypass", Some(scene), json!(true))?;
    }
    let plan = initial(&c, &all)?;
    assert_eq!(
        plan.review()["scene_selections"],
        json!(["B", "C", "D", "E", "F", "G", "H", "A"])
    );
    assert_eq!(plan.review()["request_count"], 26);
    let bound = Binding::new(&all, &c, Purpose::Working)?;
    assert_eq!(bound.max_settings_requests(), 26);
    let original = rehearsal::inserted(&bound)?;
    let defaults = bound.inspect(&original, true)?;
    for issue in 0..3 {
        let mut wrong = Preset::decode(original.as_slice())?;
        let block = &mut wrong.chains[0].models[1];
        match issue {
            0 => block.params[3].param_values[1] = ParamValue::from_float(0.1),
            1 => block.params[0].expression = Some(1),
            _ => wrong.bypass[0].columns[1].scenes[7].bypass = true,
        }
        assert!(
            Delta::new(
                &defaults,
                &defaults,
                &defaults,
                &bound,
                &wrong.encode_to_vec(),
                None
            )
            .is_err()
        );
    }
    Ok(())
}

// Derive test observations through the same canonical private-record decoder
// used for replay. No real catalog, preset or hardware handle is involved.
pub(super) fn observation(t: u64, scene: char, bytes: &[u8]) -> Result<VacantGrid> {
    let grid = VacantGrid::example(t, 7, true, listing(), &scene_catalog(), bytes.to_vec())?;
    let mut report = grid.report(true)?;
    report["binding"]["active_scene"] = json!(scene as u8 - b'A');
    report["active_scene"] = json!(scene);
    let (directory, catalog) = grid.target_data();
    VacantGrid::decode(
        &serde_json::to_vec_pretty(&report)?,
        bytes,
        directory,
        catalog,
    )
}

fn initial(c: &Catalog, draft: &Draft) -> Result<Update> {
    let bound = Binding::new(draft, c, Purpose::Working)?;
    let data = rehearsal::inserted(&bound)?;
    let defaults = bound.inspect(&data, true)?;
    let history = History {
        last_structure: None,
        baseline: VacantGrid::example(1, 4, false, listing(), &scene_catalog(), blank()?)?,
        defaults: defaults.clone(),
        start_id: "synthetic".into(),
        revision: 0,
    };
    Session {
        history,
        bound,
        current: observation(4, 'A', &data)?,
        actual: defaults,
        pending: json!([]),
        manual_revision: None,
    }
    .initial()
}

pub(super) fn applied(c: &Catalog, draft: &Draft) -> Result<Session> {
    let plan = initial(c, draft)?;
    assert_eq!(plan.review()["scene_selections"], json!(["B", "A"]));
    assert_eq!(
        plan.review()["scene_assignments"].as_array().unwrap().len(),
        2
    );
    let before = plan.observed().working_grid().to_vec();
    let capture = |i: usize| {
        let mut g = Preset::decode(before.as_slice())?;
        if i >= 1 {
            g.bypass[0].columns[1].scene_mode = Some(true);
        }
        if i >= 2 {
            g.chains[0].models[1].params[0].scene_mode = true;
        }
        if i >= 3 {
            g.scene_labels[1] = "Lead".into();
        }
        if i >= 5 {
            g.bypass[0].columns[1].scenes[1].bypass = true;
        }
        if i >= 6 {
            g.chains[0].models[1].params[0].param_values[1] = ParamValue::from_float(0.75);
        }
        observation(
            5 + i as u64,
            if (4..=6).contains(&i) { 'B' } else { 'A' },
            &g.encode_to_vec(),
        )
    };
    let build = plan.review()["build_id"].as_str().unwrap().to_owned();
    let mut p = plan.authorize(&build)?;
    let intent = p.record()?;
    p.begin(capture(0)?)?;
    for (i, command) in [
        wire::GRID,
        wire::GRID,
        wire::SCENE_LABEL,
        wire::SCENE,
        wire::GRID,
        wire::GRID,
        wire::SCENE,
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(p.request(u64::MAX)?.0, command);
        let after = capture(i + 1)?;
        if i == 3 {
            assert!(
                p.accept(observation(9, 'A', after.working_grid())?)
                    .is_err()
            );
            let mut unrelated = Preset::decode(after.working_grid())?;
            unrelated.scene_labels[0] = "Extra".into();
            assert!(
                p.accept(observation(9, 'B', &unrelated.encode_to_vec())?)
                    .is_err()
            );
        }
        assert_eq!(p.next_scene()?, after.scene());
        p.accept(after)?;
    }
    let receipt = serde_json::to_vec_pretty(&p.completed_report()?)?;
    initial(c, draft)?.verify(Some((&intent, &receipt)), capture, capture(8)?)
}

#[test]
fn permit_replays_each_scene_and_returns_to_a_before_save() -> Result<()> {
    let c = Catalog::from_target(&scene_catalog())?;
    let first = lead(&c)?;
    let session = applied(&c, &first)?;
    independent(&session, &first)?;
    let status = session.status()?;
    assert_eq!(status["active_scene"], "A");
    assert_eq!(status["working"]["scenes"]["B"], "Lead");
    assert_eq!(status["working"]["R1C2"]["bypass"]["B"], true);
    assert_eq!(status["working"]["R1C2"]["controls"][KNOB]["C"], 5.0);
    assert_eq!(session.preview_cached(&first, &c)?["request_count"], 0);
    let next = first.revise(&c, "R1C2", KNOB, Some('B'), json!(8))?;
    let review = session.preview_cached(&next, &c)?;
    assert_eq!(review["request_count"], 3);
    assert_eq!(review["scene_assignments"], json!([]));
    assert_eq!(review["changes"][0]["scene"], "B");
    assert_eq!(review["changes"][0]["before"], 7.5);
    assert_eq!(review["changes"][0]["after"], 8.0);
    session.into_save(&first)?;
    Ok(())
}

#[test]
fn a_changed_scene_conflicts_only_when_the_same_value_is_targeted() -> Result<()> {
    let c = Catalog::from_target(&scene_catalog())?;
    let first = lead(&c)?;
    let session = applied(&c, &first)?;
    let mut grid = Preset::decode(session.current().working_grid())?;
    grid.chains[0].models[1].params[0].param_values[1] = ParamValue::from_float(0.9);
    grid.scene_labels[1] = "Manual".into();
    let actual = grid.encode_to_vec();
    let revised = first.revise(&c, "R1C2", KNOB, Some('B'), json!(6))?;
    let conflict = session.preview(&revised, &c, observation(20, 'A', &actual)?)?;
    assert_eq!(conflict.review()["can_apply"], false);
    assert_eq!(conflict.review()["request_count"], 0);
    assert_eq!(conflict.review()["conflicts"][0]["scene"], "B");
    let changed = first.revise(&c, "R1C2", KNOB, Some('C'), json!(6))?;
    let plan = applied(&c, &first)?.preview(&changed, &c, observation(20, 'A', &actual)?)?;
    assert_eq!(plan.review()["request_count"], 3);
    assert_eq!(
        plan.review()["pending_manual_changes"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(plan.review()["changes"][0]["scene"], "C");
    assert!(plan.require_preview("stale").is_err());
    let keep = applied(&c, &first)?.preview(&first, &c, observation(20, 'A', &actual)?)?;
    assert_eq!(keep.review()["request_count"], 0);
    let observed = keep.verify(
        None,
        |_| panic!("no writes"),
        observation(21, 'A', &actual)?,
    )?;
    let proposal = observed.status()?["manual_revision"]["yaml"]
        .as_str()
        .context("manual revision")?
        .to_owned();
    let adopt = Draft::parse(proposal.as_bytes(), &c)?;
    assert_eq!(adopt.doc.scenes[&'B'], "Manual");
    assert_eq!(
        adopt.doc.blocks["R1C2"].controls[KNOB]["B"].as_f64(),
        Some(9.)
    );
    let review = observed.preview_cached(&adopt, &c)?;
    assert_eq!(review["request_count"], 0);
    assert_eq!(review["pending_manual_changes"], json!([]));
    assert!(observed.into_save(&first).is_err());
    grid.bypass[0].columns[1].scene_mode = Some(false);
    assert!(
        applied(&c, &first)?
            .preview(&changed, &c, observation(20, 'A', &grid.encode_to_vec())?)
            .is_err()
    );
    Ok(())
}
