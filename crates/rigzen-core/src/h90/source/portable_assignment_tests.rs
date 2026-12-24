use super::*;

fn checked(report: &Value, changes: Value) -> Result<Value> {
    let edits = Adjustment::parse_list(&serde_json::to_vec(&changes)?)?;
    resolve_revision(
        report["yaml"].as_str().unwrap().as_bytes(),
        None,
        false,
        Some(&edits),
    )
}

#[test]
fn every_registered_controller_can_be_added_and_removed_without_a_library() -> Result<()> {
    for model in &BOOK.algorithms {
        let mut bank = json!({"algorithm":model.name});
        if model.name == "Rotary" {
            bank["controls"] = json!({"Mod Rate":0.25,"Mod Source":1});
        }
        let draft = json!({"format":"rigzen.h90.draft","version":1,"name":"Empty pair",
            "a":bank,"b":bank,"routing":"parallel"});
        let blank = resolve_program(&serde_json::to_vec(&draft)?, None, false)?;
        let mut add = vec![];
        let mut remove = vec![];
        for (side, at) in [('A', "a.assignments"), ('B', "b.assignments")] {
            let controls = blank["controller_assignments"][at]["controls"]
                .as_object()
                .unwrap();
            let bindings = model.mappings.iter().filter(|m| m.sides.contains(&side));
            assert_eq!(
                controls.len(),
                bindings.clone().count(),
                "{} {side}",
                model.name
            );
            for binding in bindings {
                let control = model.control_by_name(binding.key)?.name;
                let info = &controls[control];
                assert_eq!(info["actions"], json!(["add"]));
                let value = match binding.kind {
                    Kind::HotSwitch => json!({"hot_switch":info["hot_switch"],"end":0.75}),
                    Kind::Expression => json!({"expression":[0.75,0.25]}),
                    Kind::Midi => json!({"midi_cc":info["allowed_cc"][0],"range":[1,0]}),
                };
                add.push(json!({"at":at,"control":control,"value":{"expected":"unassigned","set":value}}));
                remove
                    .push(json!({"at":at,"control":control,"value":{"expected":value,"set":"unassigned"}}));
            }
        }
        let complete = checked(&blank, json!(add))?;
        assert_eq!(checked(&complete, json!(add))?["changed"], false);
        let restored = checked(&complete, json!(remove))?;
        assert_eq!(restored["native_sha256"], blank["native_sha256"]);
        assert_eq!(restored["definition"], blank["definition"]);
    }
    Ok(())
}

#[test]
fn independent_controller_changes_are_side_specific_and_survive_reopening() -> Result<()> {
    let base = sample()?.compile(PAIR, None)?.resolved_program()?;
    let table = &base["controller_assignments"];
    let a = &table["a.assignments"]["controls"];
    let b = &table["b.assignments"]["controls"];
    assert_eq!(a["Mix"]["allowed_cc"], json!([20, 21]));
    assert_eq!(a["Decay"]["hot_switch"], 2);
    assert_eq!(a["Diffusion"]["working_write"], false);
    assert_eq!(b["Tremolo Speed"]["actions"], json!(["replace", "remove"]));
    assert_eq!(table["b.assignments"]["protected_records"], 0);
    let edits = json!([
        {"at":"a.assignments","control":"Decay","value":{
            "expected":a["Decay"]["current"],"set":{"hot_switch":2,"end":0.5}}},
        {"at":"a.assignments","control":"Mix","value":{
            "expected":a["Mix"]["current"],"set":{"midi_cc":21,"range":[0.75,0.25]}}},
        {"at":"b.assignments","control":"Tremolo Speed","value":{
            "expected":b["Tremolo Speed"]["current"],"set":{"expression":[1,0]}}}
    ]);
    let changed = checked(&base, edits.clone())?;
    assert_eq!(changed["changed"], true);
    assert_eq!(changed["device_writes"], 0);
    assert_eq!(
        changed["assignment_changes"],
        json!([
            {"added":0,"removed":0,"replaced":2,"preserved":1},
            {"added":0,"removed":0,"replaced":1,"preserved":1}
        ])
    );
    let file = PortableProgram::parse(&changed["definition"])?;
    let data = &file.build()?.files["h90-offline.pgm90"];
    let raw = crate::h90::parse_native(data)?;
    let perf = performance_with(&raw, |s| {
        BOOK.named(if s == 'A' { "Room" } else { "Spring" })
    });
    assert_eq!(perf["unresolved"], json!([]));
    let assignments = &perf["assignments"];
    assert_eq!(
        assignments["A.dcay.hot_switch"]["raw_endpoints"],
        json!([0., 0.5])
    );
    assert_eq!(assignments["A.mmix.midi_cc"]["cc"], 21);
    assert_eq!(
        assignments["A.mmix.midi_cc"]["raw_endpoints"],
        json!([0.75, 0.25])
    );
    assert_eq!(assignments["B.tspd.expression"]["source_code"], 1);
    assert_eq!(
        assignments["B.tspd.expression"]["raw_endpoints"],
        json!([1., 0.])
    );
    assert_eq!(raw.algorithm_data[&'A']["dcay"], 1.23456789123456);
    assert_eq!(raw.algorithm_data[&'A']["dcay_hot_switch"], 0.5);
    assert_eq!(raw.algorithm_data[&'B']["tspd_start_exp"], 1.);
    for (side, i) in [("a", 1), ("b", 0)] {
        assert_eq!(
            changed["definition"][side]["assignments"][i],
            base["definition"][side]["assignments"][i]
        );
    }
    let same = checked(&changed, edits)?;
    assert_eq!(same["changed"], false);
    assert_eq!(same["native_sha256"], changed["native_sha256"]);
    assert_eq!(same["assignment_changes"][0]["preserved"], 3);
    let json = serde_json::to_vec(&same["definition"])?;
    let reopened = resolve_program(&json, None, false)?;
    assert_eq!(
        reopened["controller_assignments"],
        changed["controller_assignments"]
    );
    let rehearsal = crate::sound::rehearse_h90(&json, "replacement")?;
    assert_eq!(rehearsal["first"]["recall_matches"], true);
    assert_eq!(rehearsal["repeat"]["configuration_operations"], 0);
    Ok(())
}

#[test]
fn explicit_removal_and_addition_preserve_order_and_assigned_knob_protection() -> Result<()> {
    let base = sample()?.compile(PAIR, None)?.resolved_program()?;
    let controls = &base["controller_assignments"]["a.assignments"]["controls"];
    let remove = json!([{"at":"a.assignments","control":"Diffusion","value":{
        "expected":controls["Diffusion"]["current"],"set":"unassigned"}}]);
    let empty = checked(&base, remove.clone())?;
    let a = &empty["definition"]["a"];
    let before = &base["definition"]["a"]["assignments"];
    assert_eq!(a["assignments"], json!([before[0], before[2]]));
    assert_eq!(empty["assignment_changes"][0]["removed"], 1);
    assert_eq!(empty["definition"]["b"], base["definition"]["b"]);
    assert!(a["controls"].get("diff_start_exp").is_none());
    assert!(a["controls"].get("diff_end_exp").is_none());
    let open = &empty["controller_assignments"]["a.assignments"]["controls"]["Diffusion"];
    assert_eq!(open["actions"], json!(["add"]));
    assert_eq!(open["current"], "unassigned");
    assert_eq!(checked(&empty, remove.clone())?["changed"], false);
    let add = json!({"at":"a.assignments","control":"Diffusion","value":{
        "expected":"unassigned","set":{"expression":[0.1,0.9]}}});
    let knob = json!({"at":"A","control":"diff","value":42});
    assert!(checked(&base, json!([add])).is_err());
    assert!(checked(&base, json!([remove[0], knob])).is_err());
    assert!(checked(&empty, json!([knob, add])).is_err());
    assert!(checked(&empty, json!([add, knob])).is_err());
    let full = checked(&empty, json!([add]))?;
    assert_eq!(full["assignment_changes"][0]["added"], 1);
    assert_eq!(
        full["definition"]["a"]["controls"]["diff_start_exp"],
        f64::from(0.1_f32)
    );
    assert_eq!(checked(&full, json!([add]))?["changed"], false);
    assert!(checked(&full, remove).is_err());
    assert!(checked(&full, json!([knob])).is_err());
    Ok(())
}

#[test]
fn stale_malformed_and_unregistered_controller_requests_fail_as_a_unit() -> Result<()> {
    let base = sample()?.compile(PAIR, None)?.resolved_program()?;
    let current = json!({"midi_cc":20,"range":[0,1]});
    let set = json!({"midi_cc":21,"range":[1,0]});
    let good = json!({"at":"a.assignments","control":"Mix","value":{"expected":current,"set":set}});
    let old = base["definition"].clone();
    let stale = json!({"midi_cc":20,"range":[0.5,1]});
    for value in [
        json!({"expected":stale,"set":set}),
        json!({"expected":"unassigned","set":"unassigned"}),
        json!({"expected":current,"set":null}),
        json!({"expected":current}),
        json!({"set":set}),
        set.clone(),
        json!({"expected":current,"set":set,"force":true}),
        json!({"expected":current,"set":{"expression":[1,0]}}),
        json!({"expected":current,"set":{"remove":true}}),
        json!({"expected":current,"set":{"add":set}}),
        json!({"expected":current,"set":{"midi_cc":19,"range":[1,0]}}),
        json!({"expected":current,"set":{"midi_cc":21,"range":[1.1,0]}}),
        json!({"expected":{"midi_cc":22,"range":[1,0]},"set":current}),
    ] {
        let mut bad = good.clone();
        bad["value"] = value;
        assert!(checked(&base, json!([bad])).is_err(), "{bad}");
    }
    assert!(checked(&base, json!([good, good])).is_err());
    for bad in [
        json!({"at":"b.assignments","control":"Mix","value":good["value"]}),
        json!({"at":"a.assignments","control":"Decay","value":{"expected":{"hot_switch":2,"end":0.75},"set":{"hot_switch":1,"end":0.5}}}),
        json!({"at":"a.assignments","control":"Unknown","value":good["value"]}),
        json!({"at":"a.assignments","control":"Diffusion","scene":"A","value":good["value"]}),
    ] {
        assert!(checked(&base, json!([good, bad])).is_err());
    }
    let edits = Adjustment::parse_list(&serde_json::to_vec(&json!([good]))?)?;
    let source = PortableProgram::parse(&old)?;
    assert!(source.revised(&edits).is_err());
    assert!(resolve_revision(PAIR, None, false, Some(&edits)).is_err());
    let mut corrupt = old.clone();
    corrupt["a"]["controls"]["dcay_hot_switch"] = json!(0.25);
    assert!(resolve_revision(&serde_json::to_vec(&corrupt)?, None, false, Some(&edits)).is_err());
    assert_eq!(serde_json::to_value(source)?, old);
    Ok(())
}
