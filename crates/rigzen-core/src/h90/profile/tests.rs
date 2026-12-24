use super::*;
use serde_json::{Value, json};

type Files = BTreeMap<String, &'static str>;

fn defaults() -> Files {
    DEFAULTS
        .iter()
        .map(|&(key, data)| (key.to_owned(), data))
        .collect()
}

fn change(files: &mut Files, section: &str, edit: impl FnOnce(&mut Value)) {
    let mut data: Value = serde_json::from_str(files[section]).unwrap();
    edit(&mut data);
    files.insert(section.into(), serde_json::to_string(&data).unwrap().leak());
}

#[test]
fn a_position_warning_requires_both_a_loss_and_a_representable_example() {
    for (field, value) in [
        ("failed", json!(54)),
        ("exact_alternative", json!(55)),
        ("exact_alternative", json!(100)),
        ("observed_side", json!("C")),
    ] {
        let mut files = defaults();
        change(&mut files, "domains", |rows| {
            let row = rows
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|r| r["algorithm"] == "Flanger" && r["label"] == "Speed Mod")
                .unwrap();
            row["position_rounding"][field] = value;
        });
        assert!(validate(&files).is_err(), "invalid {field} accepted");
    }
}

#[test]
fn defaults_and_normalized_sections_are_valid() -> Result<()> {
    let mut files = defaults();
    validate(&files)?;
    for &(section, _) in DEFAULTS {
        change(&mut files, section, |_| {});
    }
    validate(&files)
}

#[test]
fn different_candidates_resolve_their_own_metadata() -> Result<()> {
    let mut files = defaults();
    change(&mut files, "models", |m| {
        m["algorithms"][0]["initial"]["mmix"] = json!(41)
    });
    change(&mut files, "domains", |d| d[0]["max"] = json!(80));
    change(&mut files, "menus", |m| m[0]["choices"] = json!("Low,High"));
    validate(&files)?;
    let input = Sections::Candidate(&files);
    let candidate: Book = input.read("models")?;
    let live = Live::read(input)?;
    assert_eq!(candidate.named("Room").unwrap().initial["mmix"], 41.);
    assert_eq!(live.numeric("Aggravate", 0).unwrap().max, 80.);
    assert_eq!(live.menu("Aggravate", 2, "Octave"), Some("Low,High"));
    assert_eq!(LIVE.numeric("Aggravate", 0).unwrap().max, 100.);
    assert_eq!(LIVE.menu("Aggravate", 2, "Octave"), Some("Off,On"));
    Ok(())
}

#[test]
fn missing_or_invalid_documents_fail_before_use() {
    for &(key, _) in DEFAULTS {
        let mut files = defaults();
        files.remove(key);
        assert!(validate(&files).is_err(), "{key}");
        files.insert(key.into(), "{}");
        assert!(validate(&files).is_err(), "{key}");
    }
    let mut files = defaults();
    files.insert("unknown".into(), "[]");
    assert!(validate(&files).is_err());
}

#[test]
fn malformed_sections_and_dangling_cross_references_are_rejected() {
    fn reject(key: &str, edit: impl FnOnce(&mut Value)) {
        let mut files = defaults();
        change(&mut files, key, edit);
        assert!(validate(&files).is_err(), "{key}");
    }
    reject("models", |v| {
        v["algorithms"][0]["working_inputs"][0]["index"] = json!(42)
    });
    reject("models", |v| {
        v["algorithms"][0]["initial"]["mmix"] = json!(101)
    });
    reject("models", |v| {
        v["algorithms"][0]["controls"][0]["name"] = json!("Decay")
    });
    reject("native_profiles", |v| v["firmware"] = json!("unreviewed"));
    reject("native_profiles", |v| {
        v["effects"]["Aggravate"]["controls"][0]["kind"] = json!("integer")
    });
    reject("native_profiles", |v| {
        v["effects"]["Aggravate"]["controls"][1]["object"] = json!("MIX-obj")
    });
    reject("display", |v| {
        v["Aggravate"]["controls"]["Pump Rate"]["requires"]["control"] = json!("missing")
    });
    reject("display", |v| {
        v["Aggravate"]["controls"]["Mids"]["max"] = json!(-110)
    });
    reject("display_working", |v| {
        v["PolyFlex"]["chapter"] = json!("Other chapter")
    });
    reject("display_objects", |v| {
        let map = v.as_object_mut().unwrap();
        let entry = map.values_mut().next().unwrap();
        entry["controls"]["Missing object"] = json!({"kind":"number","min":0,"max":1});
    });
    reject("native_controls", |v| {
        v["Aggravate"]["objects"]["Mix"] = json!("FUZZ-obj")
    });
    reject("native_controls", |v| {
        v["Hall"]["expression"]["4"] = json!("hilv")
    });
    reject("native_controls", |v| {
        v["Hall"]["portable"]["decimal"][0] = json!("mmix")
    });
    reject("native_controls", |v| {
        v["Looper"]["portable"]["integer"][2] = json!("other")
    });
    for bad in [
        json!(["mmix", "taps"]),
        json!(["mmix", "mmix", "sprd"]),
        json!(["missing", "taps", "sprd"]),
    ] {
        reject("native_legacy", |v| {
            v["UltraTap"]["switch_references"] = bad
        });
    }
    reject("native_legacy", |v| {
        v["MicroPitch"]["menus"]["shape"][0] = json!(1)
    });
    reject("native_legacy", |v| {
        v["Vibrato"]["controllers"]["smod"] = json!([1])
    });
    reject("assignments", |v| v[0][2]["kind"] = json!("midi_cc"));
    for (family, key, value) in [
        (
            "raw",
            "raw",
            json!({"kind":"number","min":0,"max":100,"unit":"raw","integer":true}),
        ),
        ("raw", "unknown", json!(true)),
        ("object", "side", json!("A")),
        ("object", "inputs", json!([0])),
        ("object", "unexpected", json!(true)),
    ] {
        reject("assignments", |v| {
            let spec = v
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|r| r[2].get(family).is_some())
                .unwrap();
            spec[2][key] = value;
        });
    }
    reject("assignments", |v| v[0][2]["knob"] = json!(2));
    reject("domains", |v| v[0]["max"] = json!(-1));
    reject("domains", |v| v[0]["step"] = json!(0));
    reject("domains", |v| {
        let row = v
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|r| r["dormant_subdivision"].is_number())
            .unwrap();
        row["dormant_subdivision"] = json!(32);
    });
    reject("domains", |v| {
        let row = v
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|r| r["dormant_subdivision"].is_number())
            .unwrap();
        row.as_object_mut().unwrap().remove("guarded_save");
    });
    for invalid in [
        json!([{"value":8,"auditioned":0.25,"recalled":0.25}]),
        json!([{"value":8,"auditioned":0.25,"recalled":1.01}]),
        json!([{"value":8,"auditioned":-0.25,"recalled":0.0}]),
        json!([{"value":8,"auditioned":0.25,"recalled":0.3},
               {"value":8,"auditioned":0.25,"recalled":0.4}]),
    ] {
        reject("domains", |v| {
            let row = v
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|r| r["recall_position_mismatches"].is_array())
                .unwrap();
            row["recall_position_mismatches"] = invalid;
        });
    }
    reject("domains", |v| v[0]["index"] = json!(1));
    reject("domains", |v| v[0]["widget"] = json!(19));
    reject("domains", |v| v[0]["command"] = json!("unknown"));
    reject("domains", |v| {
        let row = v
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|r| r["exercise"] == "feedback")
            .unwrap();
        row["exercise_key"] = json!("different");
    });
    reject("domains", |v| {
        let row = v
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|r| r["exercise"] == "feedback")
            .unwrap();
        row["resolution"] = json!(0);
    });
    reject("domains", |v| {
        let row = v
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|r| r["draft_object"].is_string())
            .unwrap();
        row["draft_object"] = json!("unknown");
    });
    reject("domains", |v| {
        let probe = v
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|r| r["probe"] == "time")
            .unwrap();
        probe["min"] = json!(0);
    });
    reject("domains", |v| {
        let probe = v
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|r| r["probe"] == "time")
            .unwrap();
        probe["probe"] = json!("legacy");
    });
    reject("menus", |v| {
        let probe = v
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|r| r["exercise_only"] == true)
            .unwrap();
        probe["choices"] = json!("First,Second,Third");
    });
    reject("menus", |v| v[0]["choices"] = json!("x,x"));
    reject("menus", |v| v[0]["index"] = json!(0));
    reject("activation", |v| {
        v[0]["controls"]["Low Gain"] = json!(["unknown"])
    });
    reject("activation", |v| {
        v[0]["controls"]["Unknown"] = json!(["Mdrn Room"])
    });
    reject("activation", |v| v[0]["independent"] = json!(true));
}

#[test]
fn changing_a_profile_cannot_claim_new_trials_or_readbacks() {
    let reject = |edit: fn(&mut Value)| {
        let mut files = defaults();
        change(&mut files, "models", edit);
        assert!(validate(&files).is_err());
    };
    reject(|m| m["algorithms"][0]["working_mix_trial"]["verified_percent"] = json!([14, 15, 18]));
    reject(|m| m["algorithms"][0]["code"] = json!(111));
    reject(|m| m["layouts"][0]["working_readback"] = json!(["series", "parallel"]));
    reject(|m| {
        for key in ["create", "working_readback", "creation_readback"] {
            m["layouts"][0][key] = json!(["series", "parallel"]);
        }
    });
    reject(|m| m["layouts"][0]["creation_readback"] = json!(["series", "series"]));
    reject(|m| m["series_creation_trials"] = json!([["Spring", "Spring"]]));
}

#[test]
fn guarded_positions_require_the_matching_firmware_key_and_live_rule() {
    for (key, value) in [
        ("guarded_save", json!("Head2Div-obj")),
        ("replay_only", json!(true)),
        ("display_input", json!(true)),
    ] {
        let mut files = defaults();
        change(&mut files, "domains", |v| {
            let target = v
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|r| r["guarded_save"] == "Head1Div-obj")
                .unwrap();
            target[key] = value;
        });
        assert!(validate(&files).is_err());
    }
    let mut files = defaults();
    change(&mut files, "native_profiles", |v| {
        v["firmware"] = json!("different")
    });
    assert!(validate(&files).is_err());
}

#[test]
fn object_grid_trials_cannot_grant_a_native_or_menu_edit() {
    for (path, value) in [
        ("/guarded_save", json!("Tracking-obj")),
        ("/grid_save", json!("Tracking-obj")),
        ("/display_input", json!(true)),
        ("/probe", json!("time")),
        ("/object_grid/key", json!("Other")),
        ("/object_grid/side", json!("C")),
        ("/object_grid/ticks", json!(3)),
        ("/object_grid/maximum", json!(1)),
        ("/object_grid/section", json!("")),
        ("/object_grid/labels", json!("Poly,Poly")),
    ] {
        let mut files = defaults();
        change(&mut files, "domains", |v| {
            let t = v
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|row| row["object_grid"]["key"] == "Tracking")
                .unwrap();
            if path.starts_with("/object_grid/") {
                *t.pointer_mut(path).unwrap() = value;
            } else {
                t[&path[1..]] = value;
            }
        });
        assert!(validate(&files).is_err(), "{path}");
    }
}

#[test]
fn grid_trials_cannot_enable_ordinary_or_protected_fields() {
    for (key, value) in [
        (
            "grid_trial",
            json!({"key":"scal","ticks":11,"payload_sync":true}),
        ),
        (
            "grid_trial",
            json!({"key":"key_","ticks":2,"payload_sync":true}),
        ),
        ("grid_trial", json!({"key":"key_","ticks":11})),
        ("bounds", Value::Null),
        ("guarded_save", json!("key_")),
        ("grid_save", json!("scal")),
        ("replay_only", json!(true)),
        ("display_input", json!(true)),
        ("probe", json!("object")),
    ] {
        let mut files = defaults();
        change(&mut files, "domains", |v| {
            let trial = v
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|r| r["algorithm"] == "Diatonic" && r["index"] == 9)
                .unwrap();
            trial[key] = value;
        });
        assert!(validate(&files).is_err(), "{key}");
    }
    for (key, value) in [
        ("tempo_mode", json!(true)),
        ("selectors", json!({"key_":1})),
        ("preserved_expression", json!(["key_"])),
        ("controllers", json!({"key_":[2]})),
    ] {
        let mut files = defaults();
        change(&mut files, "native_legacy", |v| v["Diatonic"][key] = value);
        assert!(validate(&files).is_err(), "{key}");
    }
}
