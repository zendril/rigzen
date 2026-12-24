use super::*;
const CAB: u32 = 12050;
const LITE: u32 = 29005;

// Synthetic numeric expectations independent of the trial's probes.
pub(in super::super) fn write(id: u32, n: usize) -> (usize, f32) {
    let i = n / 2;
    let lite = id == LITE;
    let rows = [
        (if lite { 0. } else { 1. }, 0.5),
        (0.145_832_67, 0.237_227_14),
        (0.214_602_1, 0.255_033_5),
        (if lite { 0.456_689_75 } else { 0.341_278_73 }, 0.401_761_98),
        (
            if id == MODEL { 1. } else { 0.5 },
            if id == MODEL { 0.5 } else { 0. },
        ),
    ];
    (
        if lite { 16 + i } else { 19 + i },
        if n.is_multiple_of(2) {
            rows[i].1
        } else {
            rows[i].0
        },
    )
}

pub(in super::super) fn insert(block: &mut qc::preset::Block, id: u32) {
    block.hash = id;
    if id == LITE {
        block.params.truncate(25);
        for i in [2, 10, 22, 23] {
            block.params[i]
                .param_values
                .fill(ParamValue::from_text(String::new()));
        }
    } else {
        block.params[28]
            .param_values
            .fill(ParamValue::from_float(0.));
    }
    for n in (1..10).step_by(2) {
        let (i, default) = write(id, n);
        block.params[i]
            .param_values
            .fill(ParamValue::from_float(default));
    }
}

fn room(id: u32) -> Result<(Sample, String)> {
    let (mut s, original) = sample(MODEL)?;
    let fields = original
        .split(&format!(r#"id="{MODEL}" name="#))
        .nth(1)
        .context("missing cab")?
        .split("</Model>")
        .next()
        .unwrap()
        .split("<Parameter")
        .skip(1)
        .map(|p| format!("<Parameter{p}"))
        .collect::<Vec<_>>();
    let lite = id == LITE;
    let mut xml = if lite {
        format!(
            r#"<?xml version="1.0" ?><Models><Category id="29" name="Test"><Model id="{LITE}" name="Single synthetic">"#
        )
    } else {
        r#"<?xml version="1.0" ?><Models><Category id="12" name="Test"><Model hidden="true" id="12100" name="Base" plugin_id="3" sku="13">"#.into()
    };
    let start = if lite { 16 } else { 19 };
    for (i, original) in fields.iter().take(start + 5).enumerate() {
        let p = if i >= start {
            match i-start {
                0 => format!(r#"<Parameter defaultValue="{}" hidden="true" max="100" min="0" name="ROOM MIX" steps="1001" type="float" units="%"/>"#,if lite{0}else{100}),
                1=>r#"<Parameter defaultValue="5" hidden="true" max="100" min="1" name="PRE DELAY" skew="0.6" steps="250" type="float" units="ms"/>"#.into(),
                2=>r#"<Parameter defaultValue="80" hidden="true" max="800" min="20" name="REV HI PASS" skew="0.6" steps="200" type="float" units="Hz"/>"#.into(),
                3=>format!(r#"<Parameter defaultValue="{}" hidden="true" max="20000" min="800" name="REV LOW PASS" skew="0.6" steps="200" type="float" units="Hz"/>"#,if lite{6000}else{4000}),
                _=>r#"<Parameter defaultValue="1" hidden="true" max="2" min="0" name="SIZE" stepNames="Small,Med,Large" steps="3" type="rotarySwitch" units=""/>"#.into()
            }
        } else if lite {
            if matches!(i, 2 | 10) {
                r#"<Parameter defaultValue="" name="IR PATH" type="string"/>"#.into()
            } else if i == 3 {
                r#"<Parameter defaultValue="0" max="12" min="-96" name="LEVEL" type="float" units="dB"/>"#.into()
            } else {
                r#"<Parameter hidden="true" name="Unused" type="float"/>"#.into()
            }
        } else {
            original.clone()
        };
        xml.push_str(&p);
    }
    if lite {
        xml.push_str(r#"<Parameter hidden="true" name="Unused" type="float"/><Parameter defaultValue="" name="IR NAME" type="string"/><Parameter defaultValue="" name="IR NAME" type="string"/>"#);
    } else {
        xml.push_str(&fields[24..28].concat());
        xml.push_str(r#"<Parameter defaultValue="0" hidden="true" max="1" min="0" name="PLUGIN MODE" steps="2" type="switch" units=""/>"#);
        xml.push_str(&fields[29..].concat());
        let (plugin, sku) = if id == MODEL { (21, 39) } else { (10, 27) };
        let name = qc::models::model(id).map_or("Synthetic", |m| m.name);
        xml.push_str(&format!(r#"</Model><Model clones="12100" id="{id}" name="{name}" plugin_id="{plugin}" sku="{sku}">"#));
        if id == MODEL {
            xml.push_str(r#"<Parameter defaultValue="2" hidden="true" max="2" min="0" name="ROOM SIZE" replaces="23" stepNames="Small,Med,Large" steps="3" type="comboBox" units=""/>"#);
        }
    }
    xml.push_str("</Model></Category></Models>");
    s.target = synthetic_repo(&xml);
    Ok((s, xml))
}

fn plan(s: &Sample, id: u32) -> Result<VerificationPlan> {
    VerificationPlan::hidden_room(s.source()?, 8, &[id], Isolation::default())
}

#[test]
fn exact_room_proof_only_grants_tested_shared_endpoints() -> Result<()> {
    for id in [CAB, MODEL, LITE] {
        let (s, _) = room(id)?;
        let p = plan(&s, id).with_context(|| format!("hidden room model {id}"))?;
        assert_eq!(p.review()["version"], 17);
        assert_eq!(p.review()["max_parameter_writes"], 10);
        assert_eq!(p.review()["audio_verified"], false);
        let mut board = Cabinet::new(&s)?;
        board.room = Some(id);
        let mut log = Archive::default();
        assert_eq!(log.run(&mut board)?["shared_parameters_verified"], 5);
        assert_eq!((board.inner.edits, board.inner.recalls), (11, 2));
        let mut partial = log.clone();
        partial.events.pop();
        assert!(partial.replay(&s, s.catalog()?, p.review()).is_err());
        let mut lost = log.clone();
        lost.snapshots.remove(&5);
        assert!(lost.replay(&s, s.catalog()?, p.review()).is_err());
        let book = log.replay(&s, s.catalog()?, p.review())?;
        let row = &book.tone_models(Some(id))?["models"][0];
        assert_eq!(row["hidden_room"]["audio_verified"], false);
        assert_eq!(row["catalog_session"]["shared_extended"], 5);
        assert_eq!(
            row["controls"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|c| c["hidden"] == true && c["audio_verified"] == false)
                .count(),
            5
        );
        if id == LITE {
            assert_eq!(row["catalog_session"]["requires_library"], true);
            continue;
        }
        let draft = crate::tone::Draft::parse(
            &serde_json::to_vec(&json!({
                "format":"rigzen.tone","version":1,"name":"Synthetic test","blocks":{"R1C1":{"id":id}}
            }))?,
            &book,
        )?;
        let (size, to, forbidden) = if id == MODEL {
            ("ROOM SIZE", "Med", "Small")
        } else {
            ("SIZE", "Small", "Large")
        };
        assert!(
            draft
                .revise(&s.catalog()?, "R1C1", "ROOM MIX (%)", None, json!(50))
                .is_err()
        );
        assert!(
            draft
                .revise(&book, "R1C1", size, None, json!(forbidden))
                .is_err()
        );
        assert!(
            draft
                .revise(&book, "R1C1", "PRE DELAY (ms)", None, json!(6))
                .is_err()
        );
        assert!(
            draft
                .revise(&book, "R1C1", "ROOM MIX (%)", Some('A'), json!(50))
                .is_err()
        );
        let changed = draft
            .revise(&book, "R1C1", "ROOM MIX (%)", None, json!(50))?
            .revise(&book, "R1C1", "PRE DELAY (ms)", None, json!(10))?
            .revise(&book, "R1C1", "REV HI PASS (Hz)", None, json!(100))?
            .revise(&book, "R1C1", "REV LOW PASS (Hz)", None, json!(5000))?
            .revise(&book, "R1C1", size, None, json!(to))?;
        let result = crate::tone::catalog_session::rehearse(&book, &draft, &changed)?;
        assert_eq!(result["revision_requests"], 5);
        assert_eq!(result["repeat_requests"], 0);
        assert_eq!(
            crate::tone::catalog_session::rehearse(&book, &changed, &draft)?["revision_requests"],
            5
        );
    }
    Ok(())
}

#[test]
fn hidden_room_scenes_pin_the_mode_empty_loader_and_both_measured_values() -> Result<()> {
    for id in [CAB, MODEL, LITE] {
        let (s, _) = room(id)?;
        let scene = |book: &qc::Catalog| {
            VerificationPlan::shared_scene_batch(
                s.source()?,
                8,
                &[id],
                "hidden-room",
                Isolation::default(),
                book,
            )
        };
        assert!(scene(&s.catalog()?).is_err());
        let shared = plan(&s, id)?;
        let mut receiver = Cabinet::new(&s)?;
        receiver.room = Some(id);
        let mut parent = Archive::default();
        parent.run(&mut receiver)?;
        let baseline = || parent.replay(&s, s.catalog()?, shared.review());
        let book = baseline()?;
        let trial = scene(&book)?;
        let review = trial.review().clone();
        assert_eq!(review["version"], 22);
        assert_eq!(
            review["trials"][0]["shared_plan"],
            shared.review()["plan_id"]
        );
        assert_eq!(review["shared_version"], 17);
        assert_eq!(review["controls"], 5);
        assert_eq!(review["asset_selection"], false);
        let board = |drift, fault| -> Result<_> {
            let mut board = Cabinet::new(&s)?;
            board.room = Some(id);
            board.fault = fault;
            Ok(scenes::CabinetScenes { board, drift })
        };
        let mut changed = board(
            false,
            Some((1, Fault::Hidden(if id == LITE { 22 } else { 28 }))),
        )?;
        assert!(
            Archive::default()
                .record(&mut changed, scene(&book)?)
                .is_err()
        );
        assert_eq!(
            (changed.board.inner.edits, changed.board.inner.recalls),
            (1, 0)
        );
        let mut changed = board(true, None)?;
        assert!(
            Archive::default()
                .record(&mut changed, scene(&book)?)
                .is_err()
        );
        assert_eq!(
            (changed.board.inner.edits, changed.board.inner.recalls),
            (3, 0)
        );
        let mut log = Archive::default();
        let mut target = board(false, None)?;
        log.record(&mut target, trial)?;
        assert_eq!(
            (target.board.inner.edits, target.board.inner.recalls),
            (16, 2)
        );
        let complete = log.replay(&s, book, &review)?;
        log.snapshots.remove(&5);
        assert!(log.replay(&s, baseline()?, &review).is_err());
        let row = &complete.tone_models(Some(id))?["models"][0];
        let size = if id == MODEL { "ROOM SIZE" } else { "SIZE" };
        assert_eq!(row["catalog_session"]["scene_choice_keys"], json!([size]));
        assert!(
            row["catalog_session"]["scene_numeric_keys"]
                .as_array()
                .unwrap()
                .contains(&json!("ROOM MIX (%)"))
        );
        assert_eq!(row["hidden_room"]["scope"], "shared_and_scenes");
        let mut block = json!({"id":id});
        if id == LITE {
            block["assets"] = json!(["Example"]);
            assert_eq!(row["catalog_session"]["requires_library"], true);
        }
        let draft = crate::tone::Draft::parse(
            &serde_json::to_vec(&json!({
                "format":"rigzen.tone","version":1,"name":"Synthetic room","blocks":{"R1C1":block}
            }))?,
            &complete,
        )?;
        let mut next = draft.clone();
        for control in row["controls"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["hidden"] == true && c["audio_verified"] == false)
        {
            assert_eq!(control["scenes"], true);
            let key = control["key"].as_str().unwrap();
            let values = &control["domain"]["choices"];
            assert_eq!(values.as_array().unwrap().len(), 2);
            next = next.revise(&complete, "R1C1", key, Some('B'), values[1].clone())?;
        }
        assert!(
            next.revise(&complete, "R1C1", "ROOM MIX (%)", Some('H'), json!(51))
                .is_err()
        );
        let third = if id == MODEL { "Small" } else { "Large" };
        assert!(
            next.revise(&complete, "R1C1", size, Some('H'), json!(third))
                .is_err()
        );
        assert!(
            next.revise(&complete, "R1C1", "PLUGIN MODE", Some('H'), json!(true))
                .is_err()
        );
        if id != LITE {
            let result = crate::tone::catalog_session::rehearse(&complete, &draft, &next)?;
            assert_eq!(result["revision_requests"], 12);
            assert_eq!(result["repeat_requests"], 0);
        } else {
            assert!(crate::tone::catalog_session::rehearse(&complete, &draft, &next).is_err());
        }
    }
    Ok(())
}

#[test]
fn stale_dependency_mode_or_room_shape_cannot_start_a_change() -> Result<()> {
    let (mut s, xml) = room(CAB)?;
    for index in [19, 23, 28] {
        let mut board = Cabinet::new(&s)?;
        board.room = Some(CAB);
        board.fault = Some((1, Fault::Hidden(index)));
        assert!(Archive::default().run(&mut board).is_err());
        assert_eq!((board.inner.edits, board.inner.recalls), (1, 0));
    }
    for bad in [
        xml.replace(r#"clones="12100""#, r#"clones="32100""#),
        xml.replace(r#"sku="13""#, r#"sku="12""#),
        xml.replace(r#"sku="27""#, r#"sku="25""#),
        xml.replace("PLUGIN MODE", "OTHER MODE"),
        xml.replace("Small,Med,Large", "Small,Medium,Large"),
        xml.replace("PRE DELAY", "TIME"),
        xml.replace(r#"skew="0.6""#, r#"skew="0.7""#),
        xml.replace(
            r#"type="rotarySwitch""#,
            r#"toggleOn="4" type="rotarySwitch""#,
        ),
    ] {
        s.target = synthetic_repo(&bad);
        assert!(plan(&s, CAB).is_err());
    }
    Ok(())
}
