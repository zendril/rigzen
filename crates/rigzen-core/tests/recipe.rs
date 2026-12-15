use rigzen_core::{
    Rig,
    recipe::{Recipe, Status},
};

#[test]
fn draft_round_trips_but_never_assumes_other_units_or_scenes() {
    let rig = Rig::demo();
    let original = Recipe::draft(&rig).unwrap().yaml().unwrap();
    let plan = Recipe::parse(original.as_bytes())
        .unwrap()
        .plan(&rig)
        .unwrap();
    assert_eq!(plan.unchanged, 8);
    assert!(plan.differences.is_empty());
    for (old, new) in [
        ("schema: 1", "schema: 2"),
        ("unit: dB", "unit: knob"),
        ("model: 16005", "model: 46"),
        ("scene: A", "scene: X"),
        ("name: Soundcheck", "name: Stranger"),
        ("firmware: synthetic", "firmware: wrong"),
        ("scene: A", "scene: B"),
    ] {
        let invalid = original.replacen(old, new, 1);
        assert!(
            Recipe::parse(invalid.as_bytes())
                .and_then(|r| r.plan(&rig))
                .is_err(),
            "{old} → {new}"
        );
    }
    let mut draft = Recipe::draft(&rig).unwrap();
    draft.qc.as_mut().unwrap().controls[0].value = 13.;
    assert!(draft.plan(&rig).is_err());
}

#[test]
fn separates_three_way_conflicts_from_unrelated_manual_edits() {
    let rig = Rig::demo();
    let mut recipe = Recipe::draft(&rig).unwrap();
    let items = &mut recipe.qc.as_mut().unwrap().controls;
    items[0].value = -2.;
    items[1].base = 2.;
    items[1].value = 2.;
    items[2].base = 1.;
    items[2].value = 3.;
    items[3].base = 1.;
    let plan = recipe.plan(&rig).unwrap();
    assert_eq!(plan.unchanged, 4);
    assert_eq!(plan.conflicts, 1);
    assert!(matches!(plan.differences[0].status, Status::Change));
    assert!(matches!(plan.differences[1].status, Status::PreserveManual));
    assert!(matches!(plan.differences[2].status, Status::Conflict));
    assert!(matches!(plan.differences[3].status, Status::AlreadyApplied));
    let id = plan.plan_id;
    recipe.qc.as_mut().unwrap().controls[0].value = -1.;
    assert_ne!(recipe.plan(&rig).unwrap().plan_id, id);
}

#[test]
fn rejects_multiple_documents_duplicate_keys_and_nonfinite_values() {
    let rig = Rig::demo();
    let draft = Recipe::draft(&rig).unwrap().yaml().unwrap();
    for yaml in [
        format!("{draft}\n---\n{draft}"),
        format!("schema: 1\n{draft}"),
        draft
            .lines()
            .map(|line| {
                if line.trim_start().starts_with("value:") {
                    "    value: .nan"
                } else {
                    line
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
    ] {
        assert!(
            Recipe::parse(yaml.as_bytes())
                .and_then(|r| r.plan(&rig))
                .is_err()
        );
    }
}
