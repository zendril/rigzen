//! Synthetic menu trials never leave this test process.
use super::*;
use crate::qc::{
    catalog_mic::{self, Menu},
    source::repository::tests::example_for,
};

const CAB: u32 = 12079;
const LEFT: &str = "IR SELECTOR [1]";
const RIGHT: &str = "IR SELECTOR [9]";

fn fixture() -> Result<(Catalog, BTreeMap<usize, Menu>)> {
    let (grid, raw) = catalog_mic::fixture()?;
    let cat = Catalog::from_target(&example_for(&grid, "token", false))?;
    let menus = catalog_mic::menus(&cat, CAB, &raw)?;
    Ok((cat, menus))
}

fn base(cat: &Catalog) -> Result<Draft> {
    Draft::parse(
        br#"{"format":"rigzen.tone","version":1,"name":"Test","blocks":{"R1C2":{"id":12079}}}"#,
        cat,
    )
}

#[test]
fn microphone_evidence_is_local_atomic_and_bound_to_one_device_and_cabinet() -> Result<()> {
    let (mut cat, proof) = fixture()?;
    let portable = cat.encode()?;
    let sha = cat.target_sha()?;
    let device = digest(b"device");
    let mut incomplete = proof.clone();
    incomplete.remove(&9);
    assert!(cat.add_verified_mics(&sha, &device, incomplete).is_err());
    for problem in 0..4 {
        let mut invalid = proof.clone();
        let menu = invalid.get_mut(&9).unwrap();
        match problem {
            0 => menu.model = 12081,
            1 => menu.index = 1,
            2 => menu.default_key = "Series_Example_B".into(),
            _ => menu.choices.clear(),
        }
        assert!(cat.add_verified_mics(&sha, &device, invalid).is_err());
    }
    assert!(
        cat.add_verified_mics(&digest(b"wrong catalog"), &device, proof.clone())
            .is_err()
    );
    assert!(cat.verified_mics(CAB).is_empty());
    let before = cat.tone_models(Some(CAB))?;
    assert!(before["models"][0]["controls"][1]["selector"]["choices"].is_null());
    assert!(before["models"][0]["catalog_session"]["mic_keys"].is_null());
    assert!(
        base(&cat)?
            .revise(&cat, "R1C2", LEFT, None, json!({"label":"C"}))
            .is_err()
    );

    cat.add_verified_mics(&sha, &device, proof.clone())?;
    cat.add_verified_mics(&sha, &device, proof.clone())?;
    assert!(
        cat.add_verified_mics(&sha, &digest(b"other unit"), proof.clone())
            .is_err()
    );
    let mut renamed = proof.clone();
    *renamed
        .get_mut(&1)
        .unwrap()
        .choices
        .get_mut("Series_Example_C")
        .unwrap() = "Other".into();
    assert!(cat.add_verified_mics(&sha, &device, renamed).is_err());
    assert_eq!(cat.verified_mics(CAB), proof);
    assert!(cat.verified_mics(12081).is_empty());
    assert_eq!(cat.encode()?, portable);
    assert!(Catalog::load(&portable)?.verified_mics(CAB).is_empty());

    let detail = cat.tone_models(Some(CAB))?;
    let model = &detail["models"][0];
    assert_eq!(model["verified_mic_channels"], 2);
    assert_eq!(model["catalog_session"]["mic_keys"], json!([LEFT, RIGHT]));
    let query = cat.query(Some(CAB), None, None)?;
    for (i, count) in [(1, 3), (9, 2)] {
        let control = &model["controls"][i];
        assert_eq!(control["shared"], true);
        assert_eq!(control["scenes"], false);
        assert_eq!(control["access"]["author"], "factory_selector");
        let selector = &control["selector"];
        assert_eq!(selector["choices"].as_array().unwrap().len(), count);
        assert_eq!(
            selector["initial"],
            json!({"key":"Series_Example_A","label":"A"})
        );
        assert_eq!(query["model"]["controls"][i]["selector"], *selector);
        assert_eq!(query["model"]["tone"]["controls"][i]["selector"], *selector);
    }
    assert!(!detail.to_string().contains(&device));
    Ok(())
}

#[test]
fn draft_normalizes_exact_factory_keys_and_restores_inheritance_without_a_scene_edit() -> Result<()>
{
    let (mut cat, proof) = fixture()?;
    cat.add_verified_mics(&cat.target_sha()?, &digest(b"device"), proof)?;
    let original = base(&cat)?;
    let key = json!({"key":"Series_Example_C"});
    let by_label = original.revise(&cat, "R1C2", LEFT, None, json!({"label":"C"}))?;
    let by_key = original.revise(&cat, "R1C2", LEFT, None, key.clone())?;
    assert_eq!(by_label.id()?, by_key.id()?);
    assert_eq!(by_label.doc.blocks["R1C2"].controls[LEFT], key);
    let yaml = by_label.yaml()?;
    assert_eq!(Draft::parse(yaml.as_bytes(), &cat)?.id()?, by_key.id()?);
    let without_proof = Catalog::load(&cat.encode()?)?;
    assert!(Draft::parse(yaml.as_bytes(), &without_proof).is_err());
    assert!(by_label.isolated_settings().is_err());
    assert!(by_label.reviewed_definition().is_err());
    assert!(by_label.serial_settings(true)?[&1].1.is_empty());

    let both = by_label.revise(&cat, "R1C2", RIGHT, None, json!({"label":"B"}))?;
    let copied = both.revise(&cat, "scenes", "copy", Some('H'), json!("A"))?;
    assert_eq!(copied.id()?, both.id()?);
    let inherited = both.revise(&cat, "R1C2", RIGHT, None, json!({"inherit":true}))?;
    both.check_retained(&inherited)?;
    assert_eq!(inherited.id()?, by_key.id()?);
    let mut grid = DraftGrid::default();
    grid.apply(&by_label, None)?;
    assert_eq!(grid.preview(&by_key)?["change_count"], 0);
    let snapshot = grid.snapshot()?;
    assert!(DraftGrid::restore(&snapshot, &without_proof).is_err());
    let mut restored = DraftGrid::restore(&snapshot, &cat)?;
    let preview = restored.preview(&original)?;
    assert_eq!(preview["changes"][0]["before"], key);
    assert!(preview["changes"][0]["after"].is_null());
    assert_eq!(
        restored.save(&by_key, &cat)?["draft_roundtrip_matches"],
        true
    );
    Ok(())
}

#[test]
fn selectors_reject_scene_maps_unknown_channels_ambiguity_and_custom_files() -> Result<()> {
    let (mut cat, mut proof) = fixture()?;
    proof
        .get_mut(&1)
        .unwrap()
        .choices
        .insert("Series_Example_B".into(), "C".into());
    cat.add_verified_mics(&cat.target_sha()?, &digest(b"device"), proof)?;
    let start = base(&cat)?;
    for value in [
        json!("Series_Example_C"),
        json!({"label":"C"}),
        json!({"label":"A","key":"Series_Example_A"}),
        json!({"custom_ir":"Cab"}),
        json!({"key":"Unknown"}),
        json!({"key":"file.wav"}),
        json!({"A":{"label":"A"}}),
        json!({}),
    ] {
        assert!(start.revise(&cat, "R1C2", LEFT, None, value).is_err());
    }
    let key = json!({"key":"Series_Example_C"});
    for (name, scene) in [(LEFT, Some('B')), (RIGHT, None), ("IR SELECTOR [2]", None)] {
        assert!(
            start
                .revise(&cat, "R1C2", name, scene, key.clone())
                .is_err()
        );
    }
    let explicit = start.revise(&cat, "R1C2", LEFT, None, key)?;
    assert!(
        explicit
            .revise(&cat, "R1C2", LEFT, Some('B'), json!({"inherit":true}))
            .is_err()
    );
    Ok(())
}
