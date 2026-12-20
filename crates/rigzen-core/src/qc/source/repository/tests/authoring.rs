//! Synthetic declaration layouts. Never require a developer's private catalog.
use super::*;
use crate::tone::{Draft, DraftGrid, Tone};

mod routing;

const RULES: &str = concat!(
    r#"<Model hidden="true" id="50101" name="Root" plugin_id="7" sku="9">"#,
    r#"<Parameter defaultValue="1" max="10" min="0" name="Gain" type="float" units=""/>"#,
    r#"<Parameter max="1" min="0" name="Sync" stepNames="Off,On" steps="2" type="switch"/>"#,
    r#"<Parameter max="500" min="1" name="Time" showAsInteger="true" toggleOff="1" type="float" units="ms"/>"#,
    r#"<Parameter max="5" min="4" name="Note" stepNames="Fast,Slow" steps="2" toggleOn="1" type="rotarySwitch"/>"#,
    r#"<Parameter max="100" min="20" name="Frequency" type="float" units="Hz" xValues="0,0.25,1" yValues="20,60,100"/>"#,
    r#"<Parameter max="10" min="0" name="Pan" type="float" units=""/>"#,
    r#"<Parameter max="10" min="0" name="Pan" type="float" units=""/>"#,
    r#"<Parameter max="MISSING" min="0" name="Protected" type="float" units=""/>"#,
    r#"<Parameter hidden="true" max="10" min="0" name="Hidden" type="float" units=""/>"#,
    r#"<Parameter dynamic="true" max="10" min="0" name="Dynamic" type="float" units=""/>"#,
    r#"<Parameter linkedSceneMode="1" max="10" min="0" name="Linked" type="float" units=""/>"#,
    r#"<Parameter name="Meter" type="meter"/></Model>"#,
    r#"<Model clones="50101" id="50102" name="Example"><Parameter defaultValue="0" max="12" min="-12" name="Level" replaces="0" skew="2" steps="101" type="float" units="dB"/></Model>"#,
    r#"<Model id="50103" name="Other"><Parameter name="Unknown" type="string"/></Model>"#,
    r#"<Model id="16005" name="Gain"><Parameter max="12" min="-60" name="LEVEL" skew="3.8018" steps="500" type="float" units="dB"/><Parameter max="1" min="-1" name="PAN" type="float" units=""/><Parameter max="1" min="0" name="PHASE INVERT" stepNames="Normal,Inverted" steps="2" type="switch"/></Model>"#
);
fn catalog(input: &str) -> Result<Catalog> {
    Catalog::import(&zip(&member(&xml(input)), 0), "4.1.0")
}
fn sound(block: Value) -> Vec<u8> {
    json!({"format":"rigzen.tone","version":1,"name":"Test","blocks":{"R1C2":block}})
        .to_string()
        .into_bytes()
}

#[test]
fn derives_only_supported_fields_and_resolves_simple_modes() -> Result<()> {
    let c = catalog(RULES)?;
    let models = c.tone_models(None)?;
    assert_eq!(models["models"].as_array().unwrap().len(), 3);
    assert!(c.tone_models(Some(50101)).is_err());
    let data = c.tone_models(Some(50102))?;
    let m = &data["models"][0];
    assert_eq!(m["plugin_dependencies"], json!([[7, 9]]));
    assert_eq!(m["editable"], 7);
    assert_eq!(m["controls"][0]["catalog_default"], "0");
    assert_eq!(m["controls"][3]["requires"]["control"], "Sync");
    assert_eq!(m["controls"][5]["key"], "Pan [5]");
    let input = sound(
        json!({"id":50102,"controls":{"Level (dB)":0,"Time (ms)":250,"Frequency (Hz)":80,"Pan [6]":3.5}}),
    );
    let draft = Draft::parse(&input, &c)?;
    let info = draft.check()?;
    let pos = &info["signal_chain"][0]["estimated_positions"];
    assert_eq!(pos["Level (dB)"], 0.25);
    assert_eq!(pos["Frequency (Hz)"], 0.625);
    assert!(pos.get("Sync").is_none());
    let yaml = draft.yaml()?;
    assert!(yaml.contains("Sync: false") && yaml.contains("catalog_sha256"));
    assert_eq!(Draft::parse(yaml.as_bytes(), &c)?.id()?, draft.id()?);
    assert!(Tone::parse(&input).is_err() && Tone::parse(yaml.as_bytes()).is_err());
    assert!(
        draft
            .revise(&c, "R1C2", "Note", None, json!("Fast"))
            .is_err()
    );
    let choice = Draft::parse(&sound(json!({"id":50102,"controls":{"Note":"Fast"}})), &c)?;
    assert!(
        choice
            .revise(&c, "R1C2", "Note", None, json!("Slow"))?
            .yaml()?
            .contains("Sync: true")
    );
    for controls in [
        json!({"Time (ms)":2.5}),
        json!({"Time (ms)":10,"Sync":true}),
        json!({"Time":12}),
        json!({"Frequency (Hz)":101}),
        json!({"Note":4}),
        json!({"Note":"Other"}),
        json!({"Sync":1}),
        json!({"Pan":1}),
        json!({"Level (dB)":-13}),
        json!({"Level (dB)":{"A":0}}),
        json!({"Protected":1}),
        json!({"Hidden":1}),
        json!({"Dynamic":1}),
        json!({"Linked":1}),
        json!({"Meter":1}),
        json!({"Gain":1}),
    ] {
        assert!(
            Draft::parse(&sound(json!({"id":50102,"controls":controls})), &c).is_err(),
            "{controls}"
        );
    }
    Ok(())
}

#[test]
fn drafts_bind_catalog_revisions_and_roundtrip_without_native_presets() -> Result<()> {
    let c = catalog(RULES)?;
    let d = Draft::parse(
        br#"format: rigzen.tone
version: 1
name: Test
blocks:
  R1C2: {id: 50102, controls: {"Level (dB)": 0}}
  R1C3: {id: 16005, controls: {"LEVEL (dB)": -6}}"#,
        &c,
    )?;
    let changed = catalog(&RULES.replace("Example", "Different"))?;
    assert!(Draft::parse(d.yaml()?.as_bytes(), &changed).is_err());
    let plain = Draft::parse(&sound(json!({"id":16005})), &c)?;
    assert!(Tone::parse(plain.yaml()?.as_bytes()).is_err());
    // Never return a smaller definition made of just the reviewed blocks.
    assert!(d.reviewed_definition().is_err());
    let updated = plain.revise(&c, "R1C2", "LEVEL (dB)", Some('B'), json!(-2.5))?;
    let draft = updated.yaml()?;
    let portable = updated.reviewed_definition()?;
    let standalone = Tone::parse(portable["yaml"].as_str().unwrap().as_bytes())?;
    let mut expected = crate::source::change_document::<Value>(draft.as_bytes())?;
    assert!(
        expected
            .as_object_mut()
            .unwrap()
            .remove("catalog_sha256")
            .is_some()
    );
    assert_eq!(serde_json::to_value(&standalone)?, expected);
    assert_eq!(updated.yaml()?, draft);
    assert_eq!(standalone.id()?, portable["definition_id"]);
    assert_eq!(portable["hardware_verified"], false);
    let mut grid = DraftGrid::default();
    let preview = grid.preview(&d)?;
    let first_id = preview["preview_id"].as_str().unwrap();
    assert_eq!(preview["insertions"], 2);
    assert_eq!(grid.apply(&d, Some(first_id))?["revision"], 1);
    assert!(grid.apply(&d, Some(first_id)).is_err());
    assert_eq!(grid.apply(&d, None)?["change_count"], 0);
    let mut saved = grid.snapshot()?;
    assert!(DraftGrid::restore(&saved, &changed).is_err());
    let mut grid = DraftGrid::restore(&saved, &c)?;
    saved["definition"]["blocks"]["R1C2"]["id"] = 50103.into();
    assert!(DraftGrid::restore(&saved, &c).is_err());
    let next = d.revise(&c, "R1C2", "Level (dB)", None, json!(-4))?;
    assert!(grid.save(&next, &c).is_err());
    let result = grid.apply(&next, None)?;
    assert_eq!(result["revision"], 2);
    assert_eq!(result["insertions"], 0);
    assert_eq!(
        result["changes"],
        json!([{"at":"R1C2","control":"Level (dB)","before":0,"after":-4}])
    );
    let restructure = grid.preview(&plain)?;
    assert!(
        restructure["structural_changes"]
            .as_array()
            .is_some_and(|ops| !ops.is_empty())
    );
    assert!(grid.apply(&plain, Some(first_id)).is_err());
    assert_eq!(grid.current()?.id()?, next.id()?);
    assert_eq!(grid.save(&next, &c)?["saved_on_device"], false);
    assert!(grid.save(&next, &c).is_err() && grid.preview(&next).is_err());
    Ok(())
}

#[test]
fn decimal_draft_checkpoints_keep_their_identity_on_reapply() -> Result<()> {
    let c = catalog(RULES)?;
    // Version 1 snapshots hash the ordered document, including decimal spelling.
    let original = concat!(
        r#"{"format":"rigzen.tone","version":1,"name":"Test","catalog_sha256":"HASH","#,
        r#""blocks":{"R1C2":{"id":50102,"model":"Example","controls":{"Level (dB)":0.0,"Pan [5]":3.0}}}}"#
    ).replace("HASH", c.draft_sha());
    let id = crate::digest(original.as_bytes());
    let stored = json!({"mode":"catalog_draft","revision":1,"saved":false,
        "definition":serde_json::from_str::<Value>(&original)?,"definition_id":id,
        "device_access":false,"device_write_allowed":false});
    let mut grid = DraftGrid::restore(&stored, &c)?;
    let next = Draft::parse(original.as_bytes(), &c)?;
    assert_ne!(next.id()?, id);
    let same = grid.apply(&next, None)?;
    assert_eq!(same["change_count"], 0);
    assert_eq!(same["definition_id"], id);
    assert_eq!(grid.snapshot()?, stored);
    let edit = next.revise(&c, "R1C2", "Level (dB)", None, json!(-1))?;
    assert_eq!(grid.preview(&edit)?["change_count"], 1);
    assert!(grid.save(&edit, &c).is_err());
    assert_eq!(grid.save(&next, &c)?["definition_id"], id);
    Ok(())
}

#[test]
fn incompatible_declarations_cannot_fall_back_to_automatic_fields() -> Result<()> {
    let bad = RULES
        .replace("0,0.25,1", "0,0,1")
        .replace("Fast,Slow", "Fast,Fast")
        .replace("steps=\"101\"", "steps=\"1\"")
        .replace("3.8018", "1");
    let c = catalog(&bad)?;
    assert!(c.tone_models(Some(16005)).is_err());
    assert_eq!(
        c.query(Some(16005), None, None)?["model"]["offline_authoring"]["reason"],
        "registry_conflict"
    );
    let detail = c.tone_models(Some(50102))?;
    assert_eq!(detail["models"][0]["editable"], 4);
    for control in [
        json!({"Note":"Fast"}),
        json!({"Frequency (Hz)":80}),
        json!({"Level (dB)":0}),
    ] {
        assert!(Draft::parse(&sound(json!({"id":50102,"controls":control})), &c).is_err());
    }
    let future = Catalog::import(&zip(&member(&xml(RULES)), 0), "4.2.0")?;
    assert_eq!(
        future.summary()["coverage"]["offline_authoring"]["cells"],
        0
    );
    assert!(future.tone_models(Some(50102)).is_err());
    for block in [
        json!({"id":50101}),
        json!({"id":50102,"model":"Wrong"}),
        json!({"id":50102,"latch":"A"}),
        json!({"id":50102,"bypass":{"A":true}}),
        json!({"id":50103,"controls":{"Unknown":"data"}}),
    ] {
        assert!(Draft::parse(&sound(block), &c).is_err());
    }
    Ok(())
}

#[test]
fn asset_dependencies_are_names_only_and_never_touch_native_paths() -> Result<()> {
    let c = catalog(concat!(
        r#"</Category><Category id="14"><Model id="51001" name="Demo"><Parameter hidden="true" name="file_name" type="string"/><Parameter max="1" min="0" name="Drive" type="float" units=""/></Model>"#,
        r#"</Category><Category id="29"><Model id="51002" name="Dual example"><Parameter name="IR PATH" type="string"/><Parameter name="LEVEL" type="float"/><Parameter name="IR PATH" type="string"/><Parameter name="LEVEL" type="float"/></Model>"#
    ))?;
    let data = c.tone_models(Some(51002))?;
    assert_eq!(data["models"][0]["required_assets"]["count"], 2);
    for block in [
        json!({"id":51001}),
        json!({"id":51001,"assets":["../asset"]}),
        json!({"id":51001,"assets":["asset.wav"]}),
        json!({"id":51002,"assets":["Left"]}),
        json!({"id":51001,"assets":["Example"],"controls":{"file_name":"fake"}}),
    ] {
        assert!(Draft::parse(&sound(block), &c).is_err());
    }
    let d = Draft::parse(
        &sound(json!({"id":51001,"assets":["Example"],"controls":{"Drive":0.2}})),
        &c,
    )?;
    assert_eq!(d.check()?["installed_assets_verified"], false);
    assert_eq!(d.check()?["signal_chain"][0]["assets"][0], "Example");
    assert!(d.reviewed_definition().is_err());
    Ok(())
}

#[test]
fn catalog_batch_keeps_library_checks_and_zero_write_replay() -> Result<()> {
    use crate::qc::assets::{Asset, AssetLibrary, Kind};
    use crate::source::Adjustment;

    let loader = concat!(
        r#"</Category><Category id="14"><Model id="14000" name="Demo">"#,
        r#"<Parameter hidden="true" name="file_name" type="string"/>"#,
        r#"<Parameter max="10" min="0" name="Drive" type="float" units=""/></Model>"#
    );
    let bytes = zip(&member(&xml(loader)), 0);
    let catalog = Catalog::from_target(&bytes)?;
    let capture = |name: &str, key: &str| Asset {
        kind: Kind::CaptureV1,
        name: name.into(),
        key: key.repeat(64),
        factory: false,
    };
    let library = AssetLibrary::new(
        "a".repeat(64),
        catalog.target_sha()?,
        vec![capture("Clean", "b"), capture("Lead", "c")],
    )?;
    let doc = sound(json!({"id":14000,"assets":["Clean"],"controls":{"Drive":2}}));
    let mut changes = Adjustment::parse_list(
        br#"[
        {"at":"R1C2","control":"Drive","value":3},
        {"at":"R1C2","control":"assets","value":["Lead"]}
    ]"#,
    )?;
    let unbound = Draft::parse(&doc, &catalog)?;
    assert!(unbound.revise_many(&catalog, &changes).is_err());
    let catalog = catalog.with_library(&library.encode()?)?;
    let draft = Draft::parse(&doc, &catalog)?;
    let mut grid = DraftGrid::default();
    grid.apply(&draft, None)?;
    let before = grid.snapshot()?;
    changes[1].value = json!(["Missing"]);
    assert!(grid.current()?.revise_many(&catalog, &changes).is_err());
    changes[1].value = json!(["Lead"]);
    changes[1].scene = Some('A');
    assert!(grid.current()?.revise_many(&catalog, &changes).is_err());
    changes[1].scene = None;
    assert_eq!(grid.snapshot()?, before);

    let revised = grid.current()?.revise_many(&catalog, &changes)?;
    assert!(revised.reviewed_definition().is_err());
    let applied = grid.apply(&revised, None)?;
    assert_eq!(applied["change_count"], 2);
    let checkpoint = grid.snapshot()?;
    assert!(DraftGrid::restore(&checkpoint, &Catalog::from_target(&bytes)?).is_err());
    let mut restored = DraftGrid::restore(&checkpoint, &catalog)?;
    let same = revised.revise(&catalog, "R1C2", "Drive", None, json!(3.0))?;
    let replay = restored.apply(&same, None)?;
    assert_eq!(replay["request_count"], 0);
    assert_eq!(replay["change_count"], 0);
    assert_eq!(restored.snapshot()?, checkpoint);
    assert_eq!(restored.save(&same, &catalog)?["saved_on_device"], false);
    Ok(())
}
