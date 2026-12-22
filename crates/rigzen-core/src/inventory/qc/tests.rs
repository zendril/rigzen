use super::*;

#[test]
fn operation_states_follow_the_loaded_inputs() -> Result<()> {
    let mut builder = Builder::default();
    let mut models = json!({"routing":{"single_row":true,"linked_serial":true,"parallel":true,
        "stereo":{"same_unit_trial_loaded":false}},
        "verified_structural_operations":["move","remove"], "verified_parallel_structural_operations":[]});
    builder.structures(&models);
    let state = |rows: &[Row], name: &str| -> Value {
        roadmap::areas(rows)
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|area| area["operations"].as_array().unwrap())
            .find(|op| op["evidence"]["control"] == name)
            .unwrap()["status"]
            .clone()
    };
    for op in ["transfer", "collapse", "stereo"] {
        assert_eq!(state(&[], op), "unverified");
        assert_eq!(state(&builder.rows, op), "blocked");
    }
    assert_eq!(state(&builder.rows, "unlink"), "partial");
    models["verified_parallel_structural_operations"] = json!(["transfer", "collapse"]);
    models["routing"]["stereo"]["same_unit_trial_loaded"] = true.into();
    builder.rows.clear();
    builder.chains(&models)?;
    for op in ["transfer", "collapse", "unlink", "stereo"] {
        assert_eq!(state(&builder.rows, op), "partial");
    }
    assert!(
        builder
            .rows
            .iter()
            .all(|r| r.stages.save == Unverified && r.stages.recall == Unverified)
    );
    Ok(())
}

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
        "isolated_test":{"settings":{"Amount":{"index":0,"insertion_normalized":0.5}}},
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
    assert_eq!(p.evidence["insertion_default_observed"], true);
    assert!(p.evidence["default_matches"].is_null());
    let hidden =
        json!({"key":"Amount","hidden":true,"shared_write_observed":true,"audio_verified":false});
    let settings = cell.parameter(0, &Value::Null, &hidden);
    assert_eq!(settings.evidence["measured_values_only"], true);
    assert_eq!(settings.evidence["audio_verified"], false);
    assert_eq!(
        cell.parameter(8, &Value::Null, &hidden).evidence["insertion_default_observed"],
        false
    );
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
