use super::*;

#[test]
fn matching_model_names_cannot_hide_scale_step_switch_or_selector_drift() {
    let source = Definition::read(&crate::qc::source::tests::install_grid("Voice")).unwrap();
    let repo = || Repository::read(&super::super::tests::example("abc", false));
    // A later and an earlier directory could be identical with the same
    // wrong catalog. Reject the mismatch against the supported profile.
    for (id, i, attribute, bad, issue) in [
        (1181, 0, "min", "0", "display_scale"),
        (1181, 4, "skew", "1", "display_scale"),
        (1181, 4, "units", "%", "display_scale"),
        (1181, 4, "max", "NaN", "display_scale"),
        (1181, 1, "stepNames", "ON,OFF", "switch_layout"),
        (24003, 4, "steps", "501", "display_steps"),
        (10002, 1, "stepNames", "Split,Normal", "selector_layout"),
        (10002, 1, "max", "2", "selector_layout"),
        (10002, 0, "toggleOn", "1", "control_condition"),
        (11000, 0, "min", "MIN_OTHER", "display_scale"),
    ] {
        let mut candidate = repo();
        let entry = candidate
            .index
            .as_mut()
            .unwrap()
            .models
            .get_mut(&id)
            .unwrap();
        entry.params[i].fields.insert(attribute.into(), bad.into());
        let (ok, report) = candidate.requirements(&source).unwrap();
        assert!(!ok);
        assert!(
            report["issues"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v.as_str().unwrap().ends_with(issue)),
            "{report}"
        );
    }
    let mut candidate = repo();
    candidate
        .index
        .as_mut()
        .unwrap()
        .models
        .get_mut(&10002)
        .unwrap()
        .params[1]
        .default = Some("1".into());
    let (matches, review) = candidate.requirements(&source).unwrap();
    assert!(matches);
    assert!(
        review["required_selector_changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|k| k == "R1.splitter.param[1]")
    );
    let report = candidate.control_review(&source).unwrap();
    assert_eq!(
        report["selectors"]["R1.splitter.param[1]"]["catalog_default"],
        "Split"
    );
    assert_eq!(
        report["issues"]["R1.splitter.param[1]"],
        "selector_requires_nondefault_value"
    );
    assert_eq!(
        report["symbols"]["R1.mixer.param[0]"]["conversion"],
        "pinned_profile"
    );
    assert_eq!(report["declared_step_counts"]["R1C4.param[4]"], 500);
    assert_eq!(report["device_rounding_verified"], false);
}

#[test]
fn nonzero_selector_base_is_separate_from_its_label_index_and_active_switch() {
    let Some(Observation::Selector(_, notes)) = read_only(7024, 3) else {
        panic!()
    };
    let mut field = Parameter {
        replace: None,
        name: "Note".into(),
        default: Some("13".into()),
        kind: "rotarySwitch".into(),
        fields: [
            ("min".into(), "7".into()),
            ("max".into(), "20".into()),
            ("steps".into(), "14".into()),
            ("stepNames".into(), notes.join(", ")),
            ("toggleOn".into(), "2".into()),
        ]
        .into(),
    };
    assert_eq!(field.ordinal(7024, 3, notes), Some(6));
    let d = Definition::read(&crate::qc::source::tests::install_grid("Example")).unwrap();
    let mut m = d.rows[0].cells[0].as_ref().unwrap().model.clone();
    m.id = 7024;
    m.parameters[2].values =
        States::Scenes(BTreeMap::from([('A', json!(true)), ('F', json!(false))]));
    let active = condition_evidence(&m, 3).unwrap();
    let other = condition_evidence(&m, 1).unwrap();
    assert_eq!(
        active["source_matches"]["scenes"],
        json!({"A":true,"F":false})
    );
    assert_eq!(
        other["source_matches"]["scenes"],
        json!({"A":false,"F":true})
    );
    assert!(field.condition_matches(7024, 3));
    field.fields.insert("toggleOff".into(), "2".into());
    assert!(!field.condition_matches(7024, 3));
    for default in ["6", "21", "13.5", "NaN"] {
        field.default = Some(default.into());
        assert_eq!(field.ordinal(7024, 3, notes), None);
    }
}
