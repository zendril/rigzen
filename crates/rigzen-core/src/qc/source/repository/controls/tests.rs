use super::*;

#[test]
fn slope_selectors_require_the_registered_display_unit() {
    for (i, name) in [(0, "HPF SLOPE"), (2, "LPF SLOPE")] {
        let mut field = Parameter {
            replace: None,
            name: name.into(),
            default: Some("2".into()),
            kind: "rotarySwitch".into(),
            fields: [
                ("min".into(), "0".into()),
                ("max".into(), "8".into()),
                ("steps".into(), "9".into()),
                (
                    "stepNames".into(),
                    "Flat, -6,-12,-18,-24,-30,-36,-42,-48".into(),
                ),
            ]
            .into(),
        };
        assert_eq!(field.descriptor_issue(4003, i), Some("selector_layout"));
        for unit in ["", "dB", "Hz"] {
            field.fields.insert("units".into(), unit.into());
            assert_eq!(field.descriptor_issue(4003, i), Some("selector_layout"));
        }
        field.fields.insert("units".into(), "dB/oct".into());
        assert_eq!(field.descriptor_issue(4003, i), None);
        assert_eq!(field.declared_default(4003, i), Some(json!("-12")));
        assert!(catalog::range(4003, i).is_none());
    }
}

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
        if id == 11000 {
            let review = candidate.control_review(&source).unwrap();
            assert_eq!(
                review["symbols"]["R1.mixer.param[0]"]["conversion"],
                "conflict"
            );
        }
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

#[test]
fn endpoints_and_position_count_do_not_prove_a_table_or_value_increment() {
    let field = Parameter {
        replace: None,
        name: "Level".into(),
        default: None,
        kind: "float".into(),
        fields: [
            ("min".into(), "-12".into()),
            ("max".into(), "12".into()),
            ("skew".into(), "LIN_SKEW".into()),
            ("units".into(), "dB".into()),
            ("steps".into(), "25".into()),
        ]
        .into(),
    };
    let mut range = catalog::Range {
        name: "Level",
        unit: "dB",
        min: -12.,
        max: 12.,
        skew: 1.,
        step_size: None,
        linear_points: None,
    };
    assert_eq!(field.scale_issue(range, None, Some(25)), None);
    range.step_size = Some(1.);
    assert_eq!(
        field.scale_issue(range, None, Some(25)),
        Some("unverified_step_size")
    );
    range.step_size = None;
    range.linear_points = Some(&[[-12., 0.], [0., 0.25], [12., 1.]]);
    assert_eq!(
        field.scale_issue(range, None, Some(25)),
        Some("unverified_point_table")
    );
}
