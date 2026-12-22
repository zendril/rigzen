//! A fake receiver independent of the calculated probes checks channel,
//! endpoint and restoration for both switches and the nonlinear dB scale.
use super::*;
mod exchange;
pub(super) mod room;
mod scenes;
use qc::source::repository::tests::{example_xml, synthetic_repo};

const GENERATED: u32 = 12001;
const LOADER: u32 = 29001;
const PAIRED_ROOM: u32 = 12002;

pub(super) fn insert(cell: &mut qc::preset::Block, id: u32) {
    cell.hash = id;
    if id == LOADER {
        cell.params = (0..25)
            .map(|i| qc::preset::Param {
                param_values: vec![ParamValue::from_float(if i == 20 { 0.5 } else { 0. }); 8],
                ..Default::default()
            })
            .collect();
        return;
    }
    for (i, p) in cell.params.iter_mut().enumerate() {
        let value = match i {
            19 | 21 if id == PAIRED_ROOM => 0.,
            0 | 8 | 24 | 26 => 0.,
            2 if id == GENERATED => 0.305,
            10 if id == GENERATED => 0.37,
            2 | 10 => 0.499_999_9,
            _ => continue,
        };
        p.param_values.fill(ParamValue::from_float(value));
    }
}

pub(super) fn write(id: u32, n: usize) -> (usize, f32) {
    if id == LOADER {
        return [(20, 0.), (20, 0.5)][n];
    }
    let cut = (if id == GENERATED { 35_f64 } else { 39_f64 } / 46.).powf(4.9594844) as f32;
    let i = match id {
        MODEL => [0, 2, 8, 10, 24, 26][n / 2],
        PAIRED_ROOM => [0, 2, 8, 10, 19, 21][n / 2],
        _ => [0, 2, 8, 10][n / 2],
    };
    let (from, to) = if matches!(i, 2 | 10) {
        (
            if id == GENERATED {
                if i == 2 { 0.305 } else { 0.37 }
            } else {
                0.499_999_9
            },
            cut,
        )
    } else {
        (0., 1.)
    };
    (i, if n.is_multiple_of(2) { to } else { from })
}

fn sample(id: u32) -> Result<(Sample, String)> {
    let mut sample = Sample::new()?;
    let plugin = id == MODEL;
    let model = if plugin { MODEL } else { SWITCH_CAB };
    if !plugin {
        let mut grid = Preset::decode(sample.cabinet.as_slice())?;
        let cab = &mut grid.chains[0].models[1];
        cab.hash = SWITCH_CAB;
        cab.params.drain(19..29);
        sample.cabinet = grid.encode_to_vec();
    }
    let mut xml = example_xml(&sample.cabinet, "token", false, "", true)
        .replace(r#"Category id="1""#, r#"Category id="12""#)
        .replace(r#"name="IR SELECTOR""#, r#"name="ir selector""#)
        .replace(r#"name="POLARITY""#, r#"name="phi""#)
        .replace(
            &format!(r#"id="{model}" name="#),
            &format!(r#"id="{id}" name="#),
        );
    if plugin {
        let marker = format!(r#"id="{id}" name="#);
        let start = xml.find(&marker).context("missing synthetic plugin")?;
        let end = start + xml[start..].find('>').context("missing plugin name")?;
        xml.insert_str(end, r#" plugin_id="1" sku="1""#);
        for name in ["ROOM LEFT", "ROOM RIGHT"] {
            xml = xml.replace(
                &format!(r#"<Parameter max="1" min="0" name="{name}" steps="2" type="switch"/>"#),
                &format!(r#"<Parameter defaultValue="0" max="1" min="0" name="{name}" stepNames="Off,On" steps="2" type="switch" units=""/>"#),
            );
        }
    }
    let start = xml
        .find(&format!(r#"id="{id}""#))
        .context("missing synthetic cabinet")?;
    let off = if plugin { "" } else { r#" min_string="OFF""# };
    let mut tail = xml.split_off(start);
    for position in [2, 6] {
        tail=tail.replacen(r#"<Parameter name="LEVEL" type="float"/>"#,
            &format!(r#"<Parameter defaultValue="0.0" displayPos="{position}" max="MAX_CABSIM_DB" min="MIN_CABSIM_DB"{off} name="LEVEL" skew="4.9594844" type="float" units="dB"/>"#),1);
    }
    xml.push_str(&tail);
    sample.target = synthetic_repo(&xml);
    Ok((sample, xml))
}

fn plan(s: &Sample, id: u32) -> Result<VerificationPlan> {
    VerificationPlan::cabinet(s.source()?, 8, &[id], Isolation::default())
}

#[test]
fn cabinet_levels_switches_room_and_full_reversal() -> Result<()> {
    for id in [GENERATED, SWITCH_CAB, MODEL] {
        let (s, _) = sample(id)?;
        let preview = plan(&s, id).with_context(|| format!("cabinet {id}"))?;
        let count = if id == MODEL { 6 } else { 4 };
        assert_eq!(preview.review()["version"], 11);
        assert_eq!(preview.review()["max_parameter_writes"], count * 2);
        assert_eq!(preview.review()["max_bypass_writes"], 0);
        let mut board = Cabinet::new(&s)?;
        board.scalars = Some(id);
        let mut log = Archive::default();
        let result = log.run(&mut board)?;
        assert_eq!(result["shared_parameters_verified"], count);
        assert_eq!((board.inner.edits, board.inner.recalls), (1 + count * 2, 2));
        let mut book = log.replay(&s, s.catalog()?, preview.review())?;
        if id == SWITCH_CAB {
            let prior = VerificationPlan::mic_bypass(s.source()?, 8, id, Isolation::default())?;
            assert_eq!(prior.review()["version"], 10);
            let mut board = Cabinet::new(&s)?;
            board.switches = true;
            let mut log10 = Archive::default();
            log10.run(&mut board)?;
            let legacy = log10.replay(&s, s.catalog()?, prior.review())?;
            assert_eq!(
                legacy.tone_models(Some(id))?["models"][0]["catalog_session"]["shared_extended"],
                2
            );
            log.replay(&s, legacy, preview.review())?;
            book = log10.replay(&s, book, prior.review())?;
        }
        let row = book.tone_models(Some(id))?["models"][0].clone();
        assert_eq!(row["catalog_session"]["shared_extended"], count);
        assert_eq!(row["catalog_session"]["scene_switches"], 0);
        assert!(
            row["controls"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["index"] == 2
                    && f["key"] == "LEVEL [2] (dB)"
                    && f["domain"]["min"] == -6
                    && f["domain"]["max"] == 0
                    && f["transfer_curve"]["min"] == -40.
                    && f["working_level"]["min"] == -6)
        );
        let draft = crate::tone::Draft::parse(
            &serde_json::to_vec(&json!({
                "format":"rigzen.tone","version":1,"name":"Cab","blocks":{"R1C1":{"id":id}}
            }))?,
            &book,
        )?;
        let mut changed = draft
            .revise(&book, "R1C1", "LEVEL [2] (dB)", None, json!(-3))?
            .revise(&book, "R1C1", "LEVEL [10] (dB)", None, json!(-6))?
            .revise(&book, "R1C1", "MIC BYPASS [8]", None, json!(true))?;
        if id == MODEL {
            changed = changed.revise(&book, "R1C1", "ROOM LEFT", None, json!(true))?;
        }
        let rehearsal = crate::tone::catalog_session::rehearse(&book, &draft, &changed)?;
        assert_eq!(
            rehearsal["revision_requests"],
            if id == MODEL { 4 } else { 3 }
        );
        assert_eq!(rehearsal["repeat_requests"], 0);
        assert!(crate::tone::catalog_session::rehearse(&s.catalog()?, &draft, &changed).is_err());
        for (key, bad) in [
            ("LEVEL [2] (dB)", json!(0.1)),
            ("LEVEL [2] (dB)", json!(-6.1)),
            ("LEVEL [2]", json!(0.2)),
            ("MIC BYPASS [8]", json!(1)),
            ("GRID MODE [7]", json!(false)),
            ("ROOM MIX", json!(1)),
            ("IR SELECTOR [1]", json!({"label":"Unknown"})),
        ] {
            assert!(
                draft.revise(&book, "R1C1", key, None, bad).is_err(),
                "{id} {key}"
            );
        }
        assert!(
            draft
                .revise(&book, "R1C1", "LEVEL [2] (dB)", Some('A'), json!(-3.))
                .is_err()
        );
        let mut damaged = log.clone();
        damaged.snapshots.remove(&5);
        assert!(damaged.replay(&s, s.catalog()?, preview.review()).is_err());
        log.events.pop();
        assert!(log.replay(&s, s.catalog()?, preview.review()).is_err());
    }
    Ok(())
}

#[test]
fn cabinet_scope_stops_before_any_change_on_a_different_insertion() -> Result<()> {
    let (mut s, xml) = sample(GENERATED)?;
    for ids in [vec![], vec![GENERATED, GENERATED], (12001..12018).collect()] {
        assert!(VerificationPlan::cabinet(s.source()?, 8, &ids, Isolation::default()).is_err());
    }
    let mut board = Cabinet::new(&s)?;
    board.scalars = Some(GENERATED);
    board.fault = Some((1, Fault::Drift));
    assert!(Archive::default().run(&mut board).is_err());
    assert_eq!((board.inner.edits, board.inner.recalls), (1, 0));
    for altered in [
        xml.replace("4.9594844", "4.9"),
        xml.replace("MAX_CABSIM_DB", "MAX_MIXER_DB"),
        xml.replace(
            r#"max="1" min="0" name="bypass""#,
            r#"hidden="true" max="1" min="0" name="bypass""#,
        ),
        xml.replace("ir selector", "file_name"),
        xml.replace(r#"name="LEVEL""#, r#"name="LEVEL" toggleOn="1""#),
    ] {
        s.target = synthetic_repo(&altered);
        assert!(plan(&s, GENERATED).is_err());
    }
    Ok(())
}

#[test]
fn visible_ir_room_size_requires_an_independent_asset_library() -> Result<()> {
    use qc::assets::{Asset, AssetLibrary, Kind};
    let mut s = Sample::new()?;
    let mut xml = format!(
        r#"<?xml version="1.0" ?><Models><Category id="29" name="Test"><Model id="{LOADER}" name="Single test">"#
    );
    for i in 0..24 {
        xml.push_str(match i {
            2|10=>r#"<Parameter hidden="true" name="IR PATH" type="string"/>"#,
            3=>r#"<Parameter defaultValue="0" max="12" min="-96" name="LEVEL" type="float" units="dB"/>"#,
            20=>r#"<Parameter defaultValue="1" max="2" min="0" name="SIZE" stepNames="Small,Med,Large" steps="3" type="rotarySwitch" units=""/>"#,
            22|23=>r#"<Parameter hidden="true" name="IR NAME" type="string"/>"#,
            _=>r#"<Parameter hidden="true" name="Unused" type="float"/>"#,
        });
    }
    xml.push_str("</Model></Category></Models>");
    s.target = synthetic_repo(&xml);
    let preview = plan(&s, LOADER)?;
    assert_eq!(preview.review()["asset_selection"], false);
    assert_eq!(preview.review()["max_parameter_writes"], 2);
    let mut board = Cabinet::new(&s)?;
    board.scalars = Some(LOADER);
    let mut log = Archive::default();
    assert_eq!(log.run(&mut board)?["shared_parameters_verified"], 1);
    let book = log.replay(&s, s.catalog()?, preview.review())?;
    let models = book.tone_models(Some(LOADER))?;
    let scope = &models["models"][0]["catalog_session"];
    assert_eq!(scope["requires_library"], true);
    assert_eq!(scope["extended_keys"], json!(["SIZE"]));
    assert_eq!(scope["shared_numeric"], 0);
    let library = AssetLibrary::new(
        device(),
        book.draft_sha().into(),
        vec![Asset {
            name: "Test".into(),
            key: "CIR_1234".into(),
            factory: false,
            kind: Kind::Ir,
        }],
    )?
    .encode()?;
    let book = book.with_library(&library)?;
    let draft = crate::tone::Draft::parse(
        &serde_json::to_vec(&json!({
            "format":"rigzen.tone","version":1,"name":"IR","blocks":{"R1C1":{"id":LOADER,"assets":["Test"]}}
        }))?,
        &book,
    )?;
    let changed = draft.revise(&book, "R1C1", "SIZE", None, json!("Small"))?;
    let rehearsal = crate::tone::catalog_session::rehearse(&book, &draft, &changed)?;
    assert_eq!(rehearsal["revision_requests"], 1);
    assert_eq!(rehearsal["repeat_requests"], 0);
    let book = scenes::verify(&s, LOADER, book)?;
    let changed = draft.revise(&book, "R1C1", "SIZE", Some('A'), json!("Small"))?;
    let scene = crate::tone::catalog_session::rehearse(&book, &draft, &changed)?;
    assert_eq!(scene["revision_requests"], 2);
    assert_eq!(scene["repeat_requests"], 0);
    s.target = synthetic_repo(&xml.replace(
        r#"max="2" min="0" name="SIZE""#,
        r#"hidden="true" max="2" min="0" name="SIZE""#,
    ));
    assert!(plan(&s, LOADER).is_err());
    Ok(())
}
