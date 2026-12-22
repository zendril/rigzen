use super::*;

#[test]
fn assignment_drafts_preserve_the_live_selection_and_verify_the_reference_restore() -> Result<()> {
    let rig = Rig::new()?;
    let mut session = rig.session()?;
    let before = session.controls_with_saving(&rig.library)?;
    let assigned = before["read_only_controls"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["control"] == "Diffusion")
        .unwrap();
    assert_eq!(assigned["reason"], "assigned");
    assert_eq!(assigned["editable"], false);
    let offer = &assigned["assignment_draft"];
    assert_eq!(offer["draft_control"], "Diffusion");
    assert_eq!(offer["working_write"], false);
    assert_eq!(offer["replace"], true);
    assert!(
        session
            .plan(&LiveRequest::Change {
                changes: vec![change("Diffusion", 22.)]
            })
            .is_err()
    );

    let make = |action| {
        session.assignment_draft(&rig.library, "Offline echo", 'A', "Diffusion", action, None)
    };
    let preserved = make(json!({"preserve":true}))?;
    assert_eq!(preserved["native_changed"], false);
    for action in [
        json!({"expression":[1.,0.25]}),
        json!({"remove":true}),
        json!({"restore":true}),
    ] {
        let result = make(action)?;
        assert_eq!(result["definition"]["name"], "Offline echo");
        assert_eq!(result["device_writes"], 0);
        assert_eq!(result["hardware_verified"], false);
        assert_eq!(result["assignment_restore"]["verified_offline"], true);
        assert_eq!(result["eligible_for_review"], false);
        let writer = NativeLibrary::new(&rig.library)?;
        let restored = writer.compile(
            result["assignment_restore"]["yaml"]
                .as_str()
                .unwrap()
                .as_bytes(),
            None,
        )?;
        assert_eq!(
            restored.report()["native_sha256"],
            preserved["native_sha256"]
        );
    }
    for bad in [
        json!({"expression":[-1.,0.25]}),
        json!({"hot_switch":2,"end":0.25}),
        json!({"remove_all":true}),
        json!({"remove":false}),
        json!({"preserve":true,"remove":true}),
    ] {
        assert!(make(bad).is_err());
    }
    let preserve = json!({"preserve":true});
    for (name, side, control) in [
        ("Session trial", 'A', "Diffusion"),
        ("Offline echo", 'B', "Diffusion"),
        ("Offline echo", 'A', "Mix"),
    ] {
        assert!(
            session
                .assignment_draft(&rig.library, name, side, control, preserve.clone(), None)
                .is_err()
        );
    }
    assert!(
        session
            .assignment_draft(
                &rig.library,
                "Offline echo",
                'A',
                "Diffusion",
                json!({"remove":true}),
                Some(json!(42.))
            )
            .is_err()
    );
    assert_eq!(before, session.controls_with_saving(&rig.library)?);
    session.restore_only = true;
    assert!(
        session
            .assignment_draft(
                &rig.library,
                "Offline echo",
                'A',
                "Diffusion",
                preserve,
                None
            )
            .is_err()
    );
    Ok(())
}

#[test]
fn removing_an_authored_addition_restores_a_vacancy_and_can_reapply_the_selection() -> Result<()> {
    // Create an unassigned library example, then recall an independent
    // program authored over that example with an added expression mapping.
    let mut rig = Rig::new()?;
    let before = &mut rig.selection.before;
    let profile = before.device_profile()?;
    let example = &before.entries[&99];
    let empty = NativeLibrary::new(&rig.library)?.compile(
        br#"{"format":"rigzen.h90.draft","version":1,"name":"Unmapped",
        "a":{"algorithm":"Room","reference":1,"assignments":{"Diffusion":{"remove":true}}}}"#,
        None,
    )?;
    let raw = empty.build_with(profile, &example.ids)?;
    rig.library = Library::replay(
        profile,
        1,
        count(1),
        directory(&[(&example.ids, &empty.program.name)]),
        [(1, raw)].into(),
    )?;
    let writer = NativeLibrary::new(&rig.library)?;
    let added = json!({"add":{"expression":[1.0,0.25]}});
    let source = json!({"format":"rigzen.h90.draft","version":1,"name":"Selected",
        "a":{"algorithm":"Room","reference":1,"assignments":{"Diffusion":added}}});
    rig.draft = writer.compile(&serde_json::to_vec(&source)?, None)?;
    let raw = rig.draft.build_with(profile, &before.entries[&SLOT].ids)?;
    let saved = Entry::decode_target(raw.into(), profile)?;
    before.entries.insert(SLOT, saved);
    let clean = capture(before, &snapshot(before, None, &[])?)?;
    rig.selection.after = clean.inventory;
    rig.selection.after.library_working = Some(comparison::performance::library(
        &parse_native(&before.entries[&SLOT].raw)?,
        &clean.working,
        ["Room", "Thru"],
    )?);
    rig.selection.intent =
        serde_json::to_vec_pretty(rig.draft.library_selection(before, SLOT)?.preview())?;
    let session = rig.session()?;
    let discovery = session.controls_with_saving(&rig.library)?;
    let row = discovery["read_only_controls"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["control"] == "Diffusion")
        .unwrap();
    let offer = &row["assignment_draft"];
    assert_eq!(row["editable"], false);
    assert_eq!(offer["origin"], "authored_addition");
    assert_eq!(offer["restore_target"], "unassigned_pinned_reference");
    assert_eq!(offer["preserve"], true);
    assert_eq!(offer["remove"], true);
    assert_eq!(offer["replace"], false);
    assert!(offer.get("setting_after_removal").is_none());
    let make = |action, setting| {
        session.assignment_draft(&rig.library, "Variation", 'A', "Diffusion", action, setting)
    };
    let preserved = make(json!({"preserve":true}), None)?;
    assert_eq!(
        preserved["definition"]["a"]["assignments"]["Diffusion"],
        added
    );
    assert_eq!(preserved["assignment_draft"]["result_assigned"], true);
    assert_eq!(preserved["assignment_actions"][0]["added"], 1);
    assert!(make(json!({"expression":[0.0,0.5]}), None).is_err());
    assert!(make(json!({"remove":true}), Some(json!(40))).is_err());
    assert!(make(json!({"remove_all":true}), None).is_err());
    for action in [json!({"restore":true}), json!({"remove":true})] {
        let removed = make(action, None)?;
        assert_eq!(removed["device_writes"], 0);
        assert_eq!(removed["changed_assignments"], json!([0, 0]));
        assert_eq!(removed["assignment_draft"]["result_assigned"], false);
        assert_eq!(removed["assignment_restore"]["scope"], "pinned_reference");
        assert_eq!(removed["assignment_restore"]["target_assigned"], false);
        assert_eq!(
            removed["assignment_reapply"]["scope"],
            "selected_assignment"
        );
        assert_eq!(removed["assignment_reapply"]["changes"][0]["value"], added);
        let compile =
            |result: &Value| writer.compile(result["yaml"].as_str().unwrap().as_bytes(), None);
        let restored = compile(&removed["assignment_restore"])?;
        assert!(restored.program.effects == empty.program.effects);
        assert_eq!(restored.report()["native_sha256"], removed["native_sha256"]);
        let reapplied = compile(&removed["assignment_reapply"])?;
        assert_eq!(
            reapplied.report()["native_sha256"],
            preserved["native_sha256"]
        );
    }
    assert_eq!(session.controls_with_saving(&rig.library)?, discovery);
    Ok(())
}
