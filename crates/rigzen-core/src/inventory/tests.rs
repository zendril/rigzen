use super::*;

fn report() -> Value {
    json!({
        "selection_id":"first","device_writes":0,
        "knobs":{"editable":2,"read_only":1},
        "controls":[
            {"algorithm":"Example","side":"A","control":"Input","address":[0,4,1],"save_probe":"native_roundtrip"},
            {"algorithm":"Example","side":"A","control":"Gain","address":[0,6,0],"save_probe":"native_roundtrip"},
            {"algorithm":"Example","side":"A","control":"Rate","address":[0,6,1],"save_probe":"no_native_field"}
        ],
        "read_only_controls":[
            {"algorithm":"Example","side":"A","control":"Mix","address":[0,6,2],"reason":"assigned","assignment_count":1,
             "assignment_draft":{"current":[0.1,0.6],"preserve":true,"remove":true}}
        ]
    })
}

#[test]
fn example_stages_do_not_conflate_discovery_reversal_or_recall() -> Result<()> {
    let mut builder = Builder::new(None)?;
    let selection = report();
    let pair = ["Example", "Thru"];
    builder.example(
        &selection,
        pair,
        &BTreeMap::from([([0, 6, 1], ("verified_pair", false))]),
    )?;
    assert!(builder.example(&selection, pair, &BTreeMap::new()).is_err());
    let result = builder.finish()?;
    let totals = &result.header["totals"]["h90_knob"];
    assert_eq!(result.header["kinds"]["h90_knob"], 3);
    assert_eq!(result.header["kinds"]["h90_effect"], 1);
    assert_eq!(result.header["kinds"]["h90_side"], 2);
    assert_eq!(totals["live"]["supported"], 2);
    assert_eq!(totals["reverse"]["supported"], 1);
    assert_eq!(totals["scene"]["not_applicable"], 3);
    assert_eq!(totals["save"]["partial"], 1);
    assert_eq!(totals["recall"]["unverified"], 3);
    let missing = &result.header["queue"]["h90"];
    assert_eq!(
        missing["editable_without_reversal"],
        json!(["h90/01/A/6/0"])
    );
    assert_eq!(
        missing["editable_without_save_probe"],
        json!(["h90/01/A/6/1"])
    );
    assert_eq!(missing["exercise_only"], json!([]));
    assert_eq!(missing["position_trial"], json!([]));
    let page = result.query(Query {
        kind: Some("h90_knob"),
        search: Some("aSSigNed"),
        stage: Some("live"),
        state: Some("blocked"),
        ..Default::default()
    })?;
    assert_eq!(page["matches"], 1);
    assert_eq!(page["rows"][0]["control"], "Mix");
    assert_eq!(
        page["rows"][0]["evidence"]["draft_actions"],
        json!(["remove", "preserve", "replace"])
    );
    assert!(!page.to_string().contains("0.6"));
    assert!(page["rows"][0]["evidence"].get("selection_id").is_none());
    Ok(())
}

#[test]
fn independent_files_and_revision_probes_leave_device_evidence_separate() -> Result<()> {
    let mut builder = Builder::new(None)?;
    builder.h90 = Some(json!({}));
    let mut blocked = report();
    blocked["independent_program"] = json!(false);
    builder.example(&blocked, ["Example", "Thru"], &BTreeMap::new())?;
    let mut ready = report();
    ready["selection_id"] = json!("private-selection");
    ready["independent_program"] = json!(true);
    ready["independent_controls"] = json!(2);
    ready["controls"][1]["draft_control"] = json!("Level");
    ready["controls"][1]["independent_revision"] = json!(true);
    builder.example(&ready, ["Example", "Thru"], &BTreeMap::new())?;
    let result = builder.finish()?;
    let h = &result.header["h90"];
    assert_eq!(h["independent_programs"], 1);
    assert_eq!(h["independent_controls"], 2);
    assert_eq!(h["independent_revisions"], 1);
    assert_eq!(h["save_probes_passed"], 2);
    let counts = &result.header["totals"]["h90_program"];
    assert_eq!(counts["author"], json!({"supported":1,"blocked":1}));
    assert_eq!(counts["recall"], json!({"unverified":2}));
    let page = result.query(Query {
        kind: Some("h90_program"),
        stage: Some("author"),
        state: Some("blocked"),
        ..Default::default()
    })?;
    assert_eq!(page["matches"], 1);
    assert_eq!(page["rows"][0]["reason"], "requires_library_example");
    assert!(page["rows"][0]["evidence"]["file_controls"].is_null());
    let knobs = result.query(Query {
        kind: Some("h90_knob"),
        search: Some("Gain"),
        ..Default::default()
    })?;
    assert_eq!(knobs["rows"][1]["evidence"]["file_control"], "Level");
    assert!(!knobs.to_string().contains("private-selection"));
    Ok(())
}

#[test]
fn restricted_knobs_and_inactive_probes_do_not_authorize_full_domains() -> Result<()> {
    let mut b = Builder::new(None)?;
    b.h90 = Some(json!({}));
    let mut trial = report();
    let knob = &mut trial["controls"][1];
    knob["min"] = (-100).into();
    knob["max"] = 100.into();
    knob["allowed_values"] = json!([-100, 100]);
    let selector = json!({"control":"Source","active":false,"any_of":["Manual"]});
    trial["controls"][2]["activation"] = selector.clone();
    trial["read_only_controls"][0]["reason"] = "requires_selector".into();
    trial["read_only_controls"][0]["activation"] = selector;
    trial["read_only_controls"][0]["exercise_only"] = json!({"value":5});
    b.example(&trial, ["Example", "Thru"], &BTreeMap::new())?;
    let inventory = b.finish()?;
    let h = &inventory.header["h90"];
    assert_eq!(h["editable_knobs"], 2);
    assert_eq!(h["restricted_knobs"], 1);
    assert_eq!(h["save_probes_passed"], 1);
    assert_eq!(h["exercise_only"], 1);
    assert_eq!(h["inactive_editable"], 1);
    let gaps = &inventory.header["queue"]["h90"];
    assert_eq!(gaps["exercise_only"], json!(["h90/01/A/6/2"]));
    assert_eq!(
        gaps["editable_without_reversal"].as_array().unwrap().len(),
        2
    );
    let page = inventory.query(Query {
        kind: Some("h90_knob"),
        ..Default::default()
    })?;
    let rows = &page["rows"];
    assert_eq!(rows[0]["stages"]["live"], "partial");
    assert!(rows[0]["evidence"]["min"].is_null());
    assert_eq!(rows[0]["evidence"]["allowed_values"], json!([-100, 100]));
    assert_eq!(rows[2]["evidence"]["activation"]["active"], false);
    assert_eq!(rows[2]["stages"]["live"], "blocked");
    Ok(())
}

#[test]
fn a_position_proposal_is_separate_and_stays_out_of_the_queue_after_proof() -> Result<()> {
    let mut b = Builder::new(None)?;
    let mut trial = report();
    trial["read_only_controls"][0] = json!({"algorithm":"Example","side":"A",
        "control":"Mix","address":[0,6,2],"reason":"unverified_domain",
        "position_trial":{"value":0.25}});
    b.example(&trial, ["Example", "Thru"], &BTreeMap::new())?;
    trial["selection_id"] = "second".into();
    b.example(
        &trial,
        ["Example", "Thru"],
        &BTreeMap::from([([0, 6, 2], ("verified_pair", true))]),
    )?;
    let inventory = b.finish()?;
    let gaps = &inventory.header["queue"]["h90"];
    assert_eq!(gaps["position_trial"], json!(["h90/01/A/6/2"]));
    assert_eq!(gaps["exercise_only"], json!([]));
    assert_eq!(inventory.header["totals"]["h90_knob"]["live"]["blocked"], 2);
    Ok(())
}

#[test]
fn reject_invalid_and_duplicate_observations_without_partial_results() -> Result<()> {
    let mut builder = Builder::new(None)?;
    for (key, value) in [
        (
            "controls",
            json!([report()["controls"][1], report()["controls"][1]]),
        ),
        ("device_writes", json!(1)),
        ("knobs", json!({"editable":1,"read_only":1})),
        ("restoration_required", json!(true)),
    ] {
        let mut data = report();
        data[key] = value;
        assert!(
            builder
                .example(&data, ["Example", "Thru"], &BTreeMap::new())
                .is_err()
        );
        assert!(builder.rows.is_empty());
    }
    assert!(
        builder
            .example(&report(), ["Thru", "Example"], &BTreeMap::new())
            .is_err()
    );
    Ok(())
}

#[test]
fn queries_are_stable_bounded_and_reject_unknown_filters() -> Result<()> {
    let mut b = Builder::default();
    for i in (0..44).rev() {
        b.rows.push(Row::new(
            format!("qc/{i:02}"),
            "qc_other",
            "Synthetic",
            "",
            Stages::default(),
            "declaration_only",
            Value::Null,
        ));
    }
    let table = b.finish()?;
    let first = table.query(Query::default())?;
    assert_eq!(first["rows"][0]["id"], "qc/00");
    assert_eq!(first["next"], 40);
    let last = table.query(Query {
        offset: 40,
        ..Default::default()
    })?;
    assert_eq!(last["rows"].as_array().unwrap().len(), 4);
    assert!(last["next"].is_null());
    for bad in [
        Query {
            stage: Some("missing"),
            ..Default::default()
        },
        Query {
            kind: Some("foo"),
            ..Default::default()
        },
        Query {
            state: Some("supported"),
            ..Default::default()
        },
        Query {
            search: Some("  "),
            ..Default::default()
        },
        Query {
            offset: 45,
            ..Default::default()
        },
    ] {
        assert!(table.query(bad).is_err());
    }
    Ok(())
}

#[test]
fn missing_inputs_cannot_create_positive_counts() -> Result<()> {
    let result = Builder::new(None)?.finish()?;
    assert_eq!(result.header["device_writes"], 0);
    assert_eq!(result.header["rows"], 0);
    assert!(result.header["qc"].is_null() && result.header["h90"].is_null());
    assert_eq!(result.header["roadmap"].as_array().unwrap().len(), 10);
    assert!(
        result.header["roadmap"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["count"].is_null())
    );
    Ok(())
}
