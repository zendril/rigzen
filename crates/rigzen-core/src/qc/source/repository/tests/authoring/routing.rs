use super::*;
use crate::tone::catalog_session::{Start, rehearse};

const DECLARATIONS: &str = concat!(
    r#"<Model id="56" name="Sidechain Test" sidechain="1">"#,
    r#"<Parameter defaultValue="1" max="10" min="0" name="Gain" type="float" units=""/>"#,
    r#"<Parameter defaultValue="0" dynamic="true" max="8" min="0" name="Source" stepNames="Off,Follow Input,In 1,R1C1,R1C2,R1C3,R1C5,R2C2,R3C1" steps="9" type="comboBox"/></Model>"#,
    r#"</Category><Category id="13" name="External">"#,
    r#"<Model id="13004" name="FX Loop 1"><Parameter defaultValue="100" max="100" min="0" name="Mix" type="float" units="%"/></Model>"#,
    r#"<Model id="13006" name="Send 1/2"><Parameter name="Level" type="float"/></Model>"#,
    r#"<Model id="13002" name="Return 1"><Parameter defaultValue="100" max="100" min="0" name="Mix" type="float" units="%"/></Model>"#
);

#[test]
fn sidechain_is_a_checked_draft_reference_never_a_scalar_or_a_live_permission() -> Result<()> {
    let cat = catalog(DECLARATIONS)?;
    let detail = cat.tone_models(Some(56))?;
    let menu = &detail["models"][0]["sidechain"];
    assert_eq!(
        *menu,
        cat.query(Some(56), None, None)?["model"]["sidechain"]
    );
    assert_eq!(menu["offline_authoring"], true);
    assert_eq!(menu["connected_edit"], false);
    assert_eq!(menu["declared_sources"][1], "Follow Input");
    assert_eq!(detail["models"][0]["editable"], 1);
    let definition = r#"format: rigzen.tone
version: 1
name: Test
parallel_r1: {split: 2, merge: 4}
blocks:
  R1C1: {id: 56}
  R1C3: {id: 56, sidechain: R1C1}
  R2C2: {id: 56, sidechain: Follow Input}
  R1C5: {id: 56, sidechain: R2C2}
  R3C1: {id: 56, sidechain: R1C5}
"#;
    let d = Draft::parse(definition.as_bytes(), &cat)?;
    assert_eq!(d.check()?["sidechains"].as_array().unwrap().len(), 4);
    assert!(d.isolated_settings().is_err());
    assert!(d.reviewed_definition().is_err());
    assert!(Start::validate_request(&d, &cat).is_err());
    let mut grid = DraftGrid::default();
    grid.apply(&d, None)?;
    for invalid in ["R1C3", "R1C5", "R3C1", "R1C2", "R2C2", "R2C8", "Unknown"] {
        assert!(
            d.revise(&cat, "R1C3", "sidechain", None, json!(invalid))
                .is_err(),
            "{invalid}"
        );
    }
    assert!(d.revise(&cat, "R1C3", "Source", None, json!(0.2)).is_err());
    assert!(
        d.revise(&cat, "R1C3", "sidechain", Some('A'), json!("Follow Input"))
            .is_err()
    );
    assert!(
        d.revise(&cat, "R1.parallel", "merge", None, json!(5))
            .is_err()
    );
    let next = d.revise(&cat, "R1C3", "sidechain", None, json!("In 1"))?;
    let diff = grid.apply(&next, None)?;
    assert_eq!(
        diff["changes"],
        json!([{"at":"R1C3","control":"sidechain","before":"R1C1","after":"In 1"}])
    );
    assert_eq!(
        grid.preview(&Draft::parse(next.yaml()?.as_bytes(), &cat)?)?["change_count"],
        0
    );
    let only = Draft::parse(&sound(json!({"id":56,"sidechain":"In 1"})), &cat)?;
    assert!(only.isolated_settings().is_err());
    assert!(rehearse(&cat, &only, &only).is_err());
    let cleared = only.revise(&cat, "R1C2", "sidechain", None, json!({"inherit":true}))?;
    assert!(cleared.check()?.get("sidechains").is_none());
    assert!(cleared.isolated_settings().is_ok());
    for bad in [
        DECLARATIONS.replace("R1C2,R1C3", "R1C2,R1C2"),
        DECLARATIONS.replace("steps=\"9\"", "steps=\"8\""),
        DECLARATIONS.replace("sidechain=\"1\"", "sidechain=\"9\""),
        DECLARATIONS.replace("dynamic=\"true\"", "dynamic=\"false\""),
    ] {
        assert!(Draft::parse(definition.as_bytes(), &catalog(&bad)?).is_err());
    }
    Ok(())
}

#[test]
fn external_loop_uses_distinct_jacks_and_its_existing_verified_mix_encoder() -> Result<()> {
    let cat = catalog(DECLARATIONS)?;
    let m = cat.tone_models(Some(13004))?;
    assert_eq!(
        m["models"][0]["external_io"],
        json!({"sends":[1],"returns":[1],"wiring_verified":false})
    );
    let single = Draft::parse(&sound(json!({"id":13004})), &cat)?;
    let change = single.revise(&cat, "R1C2", "Mix (%)", None, json!(70))?;
    let rehearsed = rehearse(&cat, &single, &change)?;
    assert_eq!(rehearsed["revision_requests"], 1);
    assert_eq!(rehearsed["repeat_requests"], 0);
    assert_eq!(rehearsed["hardware_verified"], false);
    let data = json!({"format":"rigzen.tone","version":1,"name":"Test",
        "parallel":{"split":2,"merge":5},
        "blocks":{"R1C1":{"id":13006},"R3C2":{"id":13004},"R4C4":{"id":13002}}});
    let draft = Draft::parse(data.to_string().as_bytes(), &cat)?;
    let check = draft.check()?;
    assert_eq!(check["branch_a"], json!(["R3C2"]));
    assert_eq!(check["external_io"][0]["sends"], json!([1, 2]));
    assert_eq!(check["external_io"][0]["returns"], json!([]));
    assert_eq!(check["external_io"][1]["wiring_verified"], false);
    assert_eq!(
        check["shared_jacks"],
        json!({"sends.1":["R1C1","R3C2"],"returns.1":["R3C2","R4C4"]})
    );
    assert!(
        draft
            .revise(&cat, "R3C2", "sidechain", None, json!("Follow Input"))
            .is_err()
    );
    Ok(())
}
