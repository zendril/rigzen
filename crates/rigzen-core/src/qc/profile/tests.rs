use super::*;
use serde_json::{Value, json};

fn defaults() -> BTreeMap<String, &'static str> {
    DEFAULTS.iter().map(|&(k, v)| (k.to_owned(), v)).collect()
}

fn change(input: &str, edit: impl FnOnce(&mut Value)) -> &'static str {
    let mut data: Value = serde_json::from_str(input).unwrap();
    edit(&mut data);
    Box::leak(data.to_string().into_boxed_str())
}

#[test]
fn bundled_profile_is_complete_and_survives_json_reordering() -> Result<()> {
    let mut sections = defaults();
    validate(&sections)?;
    for section in sections.values_mut() {
        *section = change(section, |_| {});
    }
    validate(&sections)?;
    sections.remove("models");
    assert!(validate(&sections).is_err());
    sections.insert("other".to_owned(), MODELS);
    assert!(validate(&sections).is_err());
    sections.insert("models".to_owned(), MODELS);
    assert!(validate(&sections).is_err());
    Ok(())
}

#[test]
fn candidate_scale_and_catalog_are_independent_of_the_active_profile() -> Result<()> {
    let mut sections = defaults();
    let models = change(MODELS, |v| {
        v["models"][0]["name"] = json!("Synthetic Drive");
        v["layouts"][0]["controls"][0]["domain"]["max"] = json!(8);
    });
    let rules = change(CATALOG_RULES, |v| {
        v["protected_controls"]
            .as_array_mut()
            .unwrap()
            .push(json!("synthetic control"));
        v["external_io"][0]["name"] = json!("Synthetic Send");
    });
    sections.insert("models".into(), models);
    sections.insert("catalog_rules".into(), rules);
    validate(&sections)?;
    let registry = Registry::parse(models)?;
    let scale = registry.fields(8).unwrap()[0].range().unwrap();
    assert_eq!(scale.normalize(4.), Some(0.5));
    assert!(!scale.accepts(9., "knob"));
    let candidate: Rules = serde_json::from_str(rules)?;
    assert!(candidate.protected(" Synthetic Control "));
    assert!(candidate.external_jacks(13000, "Synthetic Send").is_some());
    assert!(candidate.external_jacks(13000, "Send 1").is_none());
    assert!(!RULES.protected("Synthetic Control"));
    assert_eq!(crate::qc::catalog::range(8, 0).unwrap().max, 10.);
    Ok(())
}

#[test]
fn registry_overrides_cannot_grant_operations_or_fabricate_readbacks() {
    let reject = |edit: fn(&mut Value)| {
        let mut sections = defaults();
        sections.insert("models".into(), change(MODELS, edit));
        assert!(validate(&sections).is_err());
    };
    reject(|v| v["firmware"] = json!("4.2.0"));
    reject(|v| v["tempo"]["fields"] = json!(u64::MAX));
    reject(|v| v["models"][0]["readback"]["shared_bypass"] = json!(true));
    reject(|v| v["models"][2]["bypass_index"] = json!(4));
    reject(|v| v["layouts"][0]["controls"][0]["domain"]["live_edit"] = json!("both"));
    reject(|v| v["layouts"][0]["controls"][0]["domain"]["max"] = json!(11));
    reject(|v| v["layouts"][0]["controls"][0]["name"] = json!("native [7]"));
    reject(|v| {
        let hint = v["layouts"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|l| l["id"] == 12025)
            .unwrap();
        hint["controls"][2]["domain"]["unverified_display"]["packet"] = json!([]);
    });
    reject(|v| {
        v["layouts"][2]["controls"][1]["domain"]["source_edit"] = json!("shared_and_scenes")
    });
    reject(|v| {
        v["models"].as_array_mut().unwrap().push(json!({
            "id": 99001, "name":"Synthetic", "role":"cell", "layout":8
        }));
    });
    reject(|v| {
        v["models"]
            .as_array_mut()
            .unwrap()
            .retain(|m| m["id"] != 12033);
    });
    reject(|v| {
        let cabinet = v["models"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|m| m["id"] == 12036)
            .unwrap();
        cabinet["tone_mic_session"] = json!(true);
    });
}

#[test]
fn catalog_overrides_preserve_exclusions_and_special_addresses() {
    let reject = |edit: fn(&mut Value)| {
        let mut sections = defaults();
        sections.insert("catalog_rules".into(), change(CATALOG_RULES, edit));
        assert!(validate(&sections).is_err());
    };
    reject(|v| v["firmware"] = json!("4.2.0"));
    reject(|v| v["version"] = json!(2));
    reject(|v| v["commands"] = json!([]));
    reject(|v| v["ordinary_categories"][0] = json!(27));
    reject(|v| v["ordinary_categories"][0] = json!(1));
    reject(|v| v["excluded_models"] = json!([]));
    reject(|v| v["protected_controls"] = json!(["grid mode", "plugin mode"]));
    reject(|v| v["implicit_units"][0] = json!("dB"));
    reject(|v| v["asset_loaders"][0]["kind"] = json!("capture_v2"));
    reject(|v| v["asset_loaders"][4]["channels"] = json!(1));
    reject(|v| v["external_io"][2]["returns"] = json!([2]));
    reject(|v| {
        let rooms = &mut v["cabinet"]["room_switches"];
        rooms[1]["mic_only_scenes"] = rooms[0]["mic_only_scenes"].clone();
    });
    fn room(v: &mut Value) -> &mut Value {
        &mut v["cabinet"]["room_switches"][0]["mic_only_scenes"]
    }
    reject(|v| *room(v) = Value::Null);
    reject(|v| room(v)["indices"] = json!([2, 10]));
    reject(|v| room(v)["labels"][0] = json!("Other level"));
    reject(|v| room(v)["default"] = json!("-24"));
    reject(|v| room(v)["fields"]["toggleOff"] = json!("0"));
    reject(|v| room(v)["fields"]["toggleOn"] = json!(""));
    reject(|v| v["parametric_eq"]["increment_db"] = json!(0.01));
    reject(|v| v["cabinet"]["factory_selector"]["indices"][0] = json!(2));
    reject(|v| v["cabinet"]["factory_selector"]["measured_pair"]["model"] = json!(12002));
    reject(|v| v["cabinet"]["factory_selector"]["measured_pair"]["index"] = json!(1));
    reject(|v| v["cabinet_polarity"]["indices"][0] = json!(19));
    reject(|v| v["cabinet_polarity"]["models"]["32089"][0] = json!(0));
    reject(|v| v["cabinet"]["hidden_room"]["mode"]["index"] = json!(22));
    reject(|v| v["cabinet"]["hidden_room"]["numeric"][1]["skew"] = json!(0.5));
    reject(|v| v["cabinet"]["hidden_room"]["plugins"][0]["sku"] = json!(4));
    reject(|v| v["parametric_eq"]["models"][0]["bands"] = json!(u64::MAX));
    reject(|v| v["looper_menus"][0]["index"] = json!(17));
    reject(|v| v["looper_menus"][0]["labels"] = json!("A,A"));
    reject(|v| v["effects"]["models"]["6001"]["controls"]["12"][0] = json!(1));
    reject(|v| v["effects"]["models"]["6001"]["controls"]["12"][1] = json!(0));
    reject(|v| v["effects"]["shapes"][0]["test"] = json!(60));
    reject(|v| v["effects"]["sync_groups"]["6014"]["index"] = json!(2));
    reject(|v| v["effects"]["fixed_parents"]["7025"]["parents"]["2"]["initial"] = json!(true));
    reject(|v| {
        v["effects"]["fixed_parents"]["6030"]["parents"]["8"]["controls"]["7"] = json!("MIX")
    });
    reject(|v| {
        v["effects"]["fixed_parents"]["18007"]["parents"]["15"]["controls"]["4"] = json!("MIDI CH")
    });
    reject(|v| {
        v["effects"]["parent_switches"]["18018"]["metadata"]["secondary_stomp_parameter"] =
            json!("1")
    });
    reject(|v| v["effects"]["parent_switches"]["1136"]["index"] = json!(2));
    reject(|v| v["effects"]["parent_switches"]["6004"]["controls"]["14"][2] = json!("4"));
    reject(|v| v["effects"]["parent_switches"]["16016"]["nested"]["index"] = json!(1));
    reject(|v| v["effects"]["parent_switches"]["16016"]["nested"]["child_steps"]["7"] = json!("2"));
    reject(|v| v["effects"]["alternate_parents"]["6012"]["index"] = json!(1));
    reject(|v| v["effects"]["alternate_parents"]["6025"]["fixed_sync"] = json!(5));
    reject(|v| v["effects"]["alternate_parents"]["6026"]["controls"]["5"][2] = json!("10"));
    reject(|v| v["effects"]["alternate_parents"]["6030"]["package"][0] = json!(1));
    reject(|v| {
        v["effects"]["alternate_parents"]["7039"]["selector"]["child_steps"]["7"] = json!("0")
    });
    reject(|v| v["effects"]["alternate_parents"]["18013"]["selector"]["kind"] = json!("switch"));
    reject(|v| v["multivoicer"]["interval_indices"][0] = json!(99));
    reject(|v| v["multivoicer"]["intervals"][0]["selected"][0] = json!(29));
}
