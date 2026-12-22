//! Independent synthetic bypass and cabinet archives precede the
//! measured exchange. A, B and C are deliberately fictitious selectors.
use super::*;

fn sample_at(time: u64, first: &str, second: &str) -> Result<Sample> {
    let (mut s, xml) = pair()?;
    s.observed_us = time;
    // The synthetic cabinet used for v18 has no default on its ordinary
    // numeric addresses. Provide a complete pan declaration for the
    // independent v9 bypass prerequisite.
    let xml = xml.replace(
        r#"name="Synthetic cabinet 12003">"#,
        r#"name="Synthetic cabinet 12003"><Parameter defaultValue="50" max="100" min="0" name="PAN" replaces="3" type="float" units="%"/>"#,
    );
    s.target = synthetic_repo(
        &xml.replace(r#"id="12003""#, r#"id="12001""#)
            .replace(THIRD, SECOND),
    );
    let mut grid = Preset::decode(s.cabinet.as_slice())?;
    let block = &mut grid.chains[0].models[1];
    insert(block, GENERATED);
    block.params[3]
        .param_values
        .fill(ParamValue::from_float(0.5));
    for (i, key) in [(1, first), (9, second)] {
        block.params[i]
            .param_values
            .fill(ParamValue::from_text(key.into()));
    }
    grid.bypass[0].columns[1]
        .scenes
        .fill(qc::preset::Flag { bypass: false });
    s.cabinet = grid.encode_to_vec();
    Ok(s)
}

fn archived(sample: &Sample, bypass: bool) -> Result<(Archive, Value)> {
    let verification = if bypass {
        VerificationPlan::bypass_only(sample.source()?, 8, &[GENERATED], Isolation::default())?
    } else {
        plan(sample, GENERATED)?
    };
    let mut board = Cabinet::new(sample)?;
    board.scalars = Some(GENERATED);
    board.block_bypass = bypass;
    let mut log = Archive::default();
    let review = verification.review().clone();
    log.record(&mut board, verification)?;
    Ok((log, review))
}

fn measured(s: &Sample, book: &qc::Catalog) -> Result<VerificationPlan> {
    VerificationPlan::measured_mic_exchange(s.source()?, 8, GENERATED, Isolation::default(), book)
}

#[test]
fn measured_requires_distinct_complete_matching_captures_and_fresh_scope() -> Result<()> {
    let a = sample_at(1, DEFAULT, THIRD)?;
    let b = sample_at(2, DEFAULT, THIRD)?;
    let c = sample_at(3, DEFAULT, THIRD)?;
    let (mut bypass, p9) = archived(&a, true)?;
    let (mut cab, p11) = archived(&b, false)?;
    let v9 = || bypass.replay(&a, a.catalog()?, &p9);
    let prior = || cab.replay(&b, v9()?, &p11);
    assert!(measured(&c, &v9()?).is_err());
    assert!(measured(&c, &cab.replay(&b, b.catalog()?, &p11)?).is_err());
    let book = prior()?;
    assert!(book.verified_mics(GENERATED).is_empty());
    assert!(measured(&b, &book).is_err());
    assert!(
        VerificationPlan::measured_mic_exchange(c.source()?, 8, 12004, Isolation::default(), &book)
            .is_err()
    );
    for (time, first, second) in [
        (1, DEFAULT, THIRD),
        (2, DEFAULT, SECOND),
        (2, DEFAULT, DEFAULT),
        (2, DEFAULT, "Series_Example_D"),
        (2, SECOND, THIRD),
        (2, DEFAULT, "Other_Cab_C"),
    ] {
        let changed = sample_at(time, first, second)?;
        let (log, review) = archived(&changed, false)?;
        let incomplete = log.replay(&changed, v9()?, &review)?;
        assert!(measured(&c, &incomplete).is_err());
    }
    // The old v18 mode still refuses this insertion before any mic write.
    let mut board = Cabinet::new(&c)?;
    board.exchanges = vec![GENERATED];
    assert!(Archive::default().run(&mut board).is_err());
    assert_eq!((board.inner.edits, board.inner.recalls), (1, 0));

    let test = measured(&c, &book)?;
    let review = test.review().clone();
    assert_eq!(review["version"], 21);
    assert_eq!(review["shared_v9_plan"], p9["plan_id"]);
    assert_eq!(review["cabinet_v11_plan"], p11["plan_id"]);
    assert_eq!(review["declared_defaults"]["9"], SECOND);
    assert_eq!(review["cabinets"][0]["channels"]["9"]["default_key"], THIRD);
    for (n, fault) in [
        (1, Fault::WrongInitial),
        (1, Fault::SceneMode),
        (2, Fault::WrongChannel),
        (3, Fault::Drift),
        (4, Fault::Route),
        (5, Fault::Delivery),
    ] {
        let mut board = Cabinet::new(&c)?;
        board.exchanges = vec![GENERATED];
        board.fault = Some((n, fault));
        assert!(
            Archive::default()
                .record(&mut board, measured(&c, &book)?)
                .is_err()
        );
        assert_eq!((board.inner.edits, board.inner.recalls), (n, 0));
    }

    let mut board = Cabinet::new(&c)?;
    board.exchanges = vec![GENERATED];
    let mut log = Archive::default();
    let result = log.record(&mut board, test)?;
    assert_eq!(result["version"], 21);
    assert_eq!(result["alternatives_verified"], 2);
    assert_eq!((board.inner.edits, board.inner.recalls), (5, 2));
    assert!(log.replay(&c, v9()?, &review).is_err());
    for field in ["shared_v9_plan", "cabinet_v11_plan", "version"] {
        let mut broken = review.clone();
        broken[field] = json!(18);
        assert!(log.replay(&c, prior()?, &broken).is_err());
    }
    let ready = log.replay(&c, book, &review)?;
    let row = &ready.tone_models(Some(GENERATED))?["models"][0];
    let fields = row["controls"].as_array().unwrap();
    for i in [1, 9] {
        let field = fields.iter().find(|f| f["index"] == i).unwrap();
        assert_eq!(field["selector"]["measured_pair_only"], true);
        assert_eq!(field["selector"]["matches_declaration"], i == 1);
        assert!(field["selector"]["declared_pair_only"].is_null());
        if i == 9 {
            assert_eq!(field["catalog_default"], SECOND);
            assert_eq!(field["selector"]["default_key"], THIRD);
        }
    }
    let draft = crate::tone::Draft::parse(
        &serde_json::to_vec(
            &json!({"format":"rigzen.tone","version":1,"name":"Test","blocks":{"R1C1":{"id":GENERATED}}}),
        )?,
        &ready,
    )?;
    let revise = |val| draft.revise(&ready, "R1C1", "IR SELECTOR [1]", None, val);
    assert!(revise(json!({"key":SECOND})).is_err());
    let swapped = revise(json!({"label":"C"}))?.revise(
        &ready,
        "R1C1",
        "IR SELECTOR [9]",
        None,
        json!({"key":DEFAULT}),
    )?;
    let run = crate::tone::catalog_session::rehearse(&ready, &draft, &swapped)?;
    assert_eq!(run["revision_requests"], 2);
    assert_eq!(run["repeat_requests"], 0);
    assert_eq!(
        crate::tone::catalog_session::rehearse(&ready, &swapped, &draft)?["revision_requests"],
        2
    );
    log.events.pop();
    assert!(log.replay(&c, prior()?, &review).is_err());
    cab.events.pop();
    assert!(cab.replay(&b, v9()?, &p11).is_err());
    bypass.snapshots.remove(&5);
    assert!(bypass.replay(&a, a.catalog()?, &p9).is_err());
    Ok(())
}
