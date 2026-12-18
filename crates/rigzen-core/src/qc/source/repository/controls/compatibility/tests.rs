use super::*;
use crate::qc::source::repository::tests::example;

#[test]
fn compact_discovery_and_tone_preflight_agree_on_catalog_conflicts() -> Result<()> {
    let bytes = example("abc", false);
    for (id, i, key, value, issue) in [
        (1181, 0, "units", None, "display_scale"),
        (1181, 0, "min", Some("LIN_SKEW"), "display_scale"),
        (1181, 0, "stepNames", Some("A,B"), "display_choices"),
        (1181, 0, "xValues", Some("0,1"), "unverified_point_table"),
        (1181, 0, "yValues", Some("1,10"), "unverified_point_table"),
        (1181, 0, "dynamic", Some("1"), "dynamic_control"),
        (1181, 0, "dynamic", Some("?"), "dynamic_control"),
        (1181, 1, "units", Some("Hz"), "switch_layout"),
        (1181, 4, "skew", None, "display_scale"),
        (10002, 1, "units", Some("ms"), "selector_layout"),
        (10002, 0, "toggleOn", Some("1"), "control_condition"),
        (24003, 4, "steps", None, "display_steps"),
        // Even an equal numeric constant is wrong for this control.
        (11000, 0, "min", Some("MIN_CABSIM_DB"), "display_scale"),
    ] {
        let mut repo = Repository::read(&bytes);
        let model = repo.index.as_mut().unwrap().models.get_mut(&id).unwrap();
        let control = &mut model.params[i];
        if let Some(value) = value {
            control.fields.insert(key.into(), value.into());
        } else {
            control.fields.remove(key);
        }
        let expected = format!("param[{i}].{issue}");
        for query in [None, Some(id)] {
            let view = repo.tone_catalog(query)?;
            let row = view["models"]
                .as_array()
                .unwrap()
                .iter()
                .find(|v| v["id"] == id)
                .unwrap();
            assert_eq!(row["status"], "conflict");
            assert_eq!(row["conflict"], expected);
            if query.is_some() {
                let field = &row["controls"][i];
                assert_eq!(field["conflict"], issue);
                assert_eq!(field["resolved_constants"], json!({}));
                assert!(field["default_value"].is_null());
            } else {
                assert!(row.get("controls").is_none());
            }
        }
        let err = repo.tone_dependencies(&[id].into()).unwrap_err();
        assert!(err.to_string().contains(&id.to_string()));
    }
    Ok(())
}

#[test]
fn display_hints_do_not_quantize_and_unknown_tables_cannot_replace_a_scale() -> Result<()> {
    fn parameter(repo: &mut Repository) -> &mut Parameter {
        &mut repo
            .index
            .as_mut()
            .unwrap()
            .models
            .get_mut(&1181)
            .unwrap()
            .params[0]
    }
    let mut repo = Repository::read(&example("abc", false));
    let amp = parameter(&mut repo);
    amp.default = Some("3.125".into());
    amp.fields.insert("showAsInteger".into(), "1".into());
    for flag in ["0", "false"] {
        parameter(&mut repo)
            .fields
            .insert("dynamic".into(), flag.into());
        let row = &repo.tone_catalog(Some(1181))?["models"][0];
        assert_eq!(row["status"], "checked_declarations");
        assert_eq!(row["controls"][0]["default_value"], 3.125);
    }
    let amp = parameter(&mut repo);
    amp.fields.insert("xValues".into(), "0,1".into());
    amp.fields.insert("yValues".into(), "1,10".into());
    assert!(repo.tone_dependencies(&[1181].into()).is_err());
    Ok(())
}

#[test]
fn advisory_defaults_stay_separate_from_observations_and_permissions() -> Result<()> {
    let mut repo = Repository::read(&example("abc", false));
    let models = &mut repo.index.as_mut().unwrap().models;
    let amp = &mut models.get_mut(&1181).unwrap().params;
    amp[0].default = Some("3.125".into());
    amp[1].default = Some("0".into());
    amp[2].default = Some("NaN".into());
    amp[3].default = Some("100".into());
    let mixer = &mut models.get_mut(&11000).unwrap().params;
    mixer[0].default = Some("MIN_MIXER_DB".into());
    mixer[0].fields.insert("skew".into(), "LIN_SKEW".into());
    mixer[6].default = Some("1".into());

    let view = repo.tone_catalog(Some(1181))?;
    assert_eq!(view["observed_factory_values"], false);
    assert_eq!(view["grants_write_access"], false);
    let amp = &view["models"][0]["controls"];
    assert_eq!(amp[0]["default_status"], "declared");
    assert_eq!(amp[0]["default_value"], 3.125);
    assert_eq!(amp[1]["default_value"], false);
    for i in [2, 3] {
        assert_eq!(amp[i]["default_status"], "unresolved");
        assert!(amp[i]["default_value"].is_null());
    }
    assert_eq!(amp[4]["default_status"], "missing");
    let view = repo.tone_catalog(Some(11000))?;
    let mixer = &view["models"][0]["controls"];
    assert_eq!(
        mixer[0]["resolved_constants"],
        json!({"min":-40.,"max":12.,"skew":1.})
    );
    assert_eq!(mixer[0]["default_value"], -40.);
    assert_eq!(mixer[6]["status"], "protected");
    assert_eq!(mixer[6]["default_status"], "unverified");
    assert!(mixer[6]["default_value"].is_null());
    let splitter = repo.tone_catalog(Some(10002))?;
    assert_eq!(
        splitter["models"][0]["controls"][1]["default_value"],
        "Normal"
    );
    Ok(())
}

#[test]
fn missing_or_ambiguous_layout_cannot_supply_a_typed_default() -> Result<()> {
    let mut repo = Repository::read(&example("abc", false));
    let required = [1181].into();
    assert!(repo.tone_dependencies(&required)?.is_empty());
    assert!(repo.tone_dependencies(&[99999].into()).is_err());
    let model = repo.index.as_mut().unwrap().models.get_mut(&1181).unwrap();
    model.params[0].default = Some("2".into());
    model.params.pop();
    let row = &repo.tone_catalog(Some(1181))?["models"][0];
    assert_eq!(row["conflict"], "parameter_count");
    assert_eq!(row["controls"][0]["default_status"], "unverified");
    assert!(row["controls"][0]["default_value"].is_null());
    assert!(repo.tone_dependencies(&required).is_err());
    repo.index
        .as_mut()
        .unwrap()
        .models
        .get_mut(&1181)
        .unwrap()
        .parent = Some(1181);
    let row = &repo.tone_catalog(Some(1181))?["models"][0];
    assert_eq!(row["conflict"], "unresolved_inheritance");
    assert!(row["has_plugin_dependency"].is_null());
    assert!(repo.tone_dependencies(&required).is_err());
    Ok(())
}
