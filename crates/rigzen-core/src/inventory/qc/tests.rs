use super::*;

#[test]
fn shared_and_scene_queues_require_consistent_active_insertions() {
    for history in [Value::Null, json!([]), json!([true]), json!([false, true])] {
        assert!(insertion_hold(true, &history).is_some());
        assert!(insertion_hold(false, &history).is_none());
    }
    assert_eq!(insertion_hold(true, &json!([false])), None);
}

#[test]
fn dependencies_and_complete_groups_have_separate_evidence() -> Result<()> {
    let detail = json!({
        "controls":[{"index":1,"key":"Link","working_edit_blocked":{"observed_indices":[3]}}],
        "coupled_settings":{"groups":[{"selector":"Link","observed":{"Gain":5}}],
            "isolated_trials":{"Link":{"working_group":true}}},
        "sidechain":{"offline_authoring":true,"connected_edit":true,"connected_scope":{"row":1}}
    });
    let cell = Cell {
        id: 1,
        model: "Test",
        detail: &detail,
        eligible: true,
        sidechain: Some(2),
        live: BTreeSet::from(["Amount"]),
        scenes: BTreeSet::new(),
        mic: BTreeSet::new(),
    };
    let mut rows = vec![];
    cell.groups(&mut rows)?;
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|r| r.stages.live == Partial));
    let p = cell.parameter(
        0,
        &Value::Null,
        &json!({"key":"Amount","requires":{"control":"Mode"}}),
    );
    assert_eq!(p.evidence["requires"]["control"], "Mode");
    assert_eq!(p.reason, "requires_prerequisite_settings");
    assert_eq!(
        cell.parameter(1, &Value::Null, &detail["controls"][0])
            .stages
            .live,
        Blocked
    );
    assert_eq!(
        cell.parameter(2, &Value::Null, &Value::Null).reason,
        "see_sidechain"
    );
    let linked = cell.parameter(3, &Value::Null, &Value::Null);
    assert_eq!(linked.evidence["group"], "Link");
    assert_eq!(linked.stages.live, Blocked);
    Ok(())
}
