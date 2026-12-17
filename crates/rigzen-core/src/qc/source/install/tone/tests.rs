use super::*;

fn example() -> Result<Tone> {
    Tone::parse(EXAMPLE.as_bytes())
}

#[test]
fn conversation_uses_one_grid_then_explicit_save() -> Result<()> {
    let mut tone = example()?;
    let mut qc = Simulation::default();
    let preview = qc.preview(&tone)?;
    assert_eq!(preview["insertions"], 4);
    assert_eq!(qc.snapshot()?["revision"], 0);
    let first = qc.apply(&tone, preview["preview_id"].as_str())?;
    assert_eq!(first["saved"], false);
    for (at, key, v) in [
        ("R1C2", "GAIN", 4.1),
        ("R1C2", "TREBLE", 4.5),
        ("R1C5", "MIX (%)", 18.),
    ] {
        let before = qc.snapshot()?;
        let mut yaml = serde_json::to_value(&tone)?;
        yaml["blocks"][at]["controls"][key] = json!(v);
        tone = Tone::parse(&serde_json::to_vec(&yaml)?)?;
        let check = qc.preview(&tone)?;
        assert_eq!(qc.snapshot()?, before);
        assert_eq!(check["insertions"], 0);
        assert_eq!(check["request_count"], 1, "{check}");
        assert_eq!(check["changes"][0]["at"], at);
        assert_eq!(check["changes"][0]["control"], key);
        assert_eq!(
            check["changes"][0]["from"].as_f64(),
            before["definition"]["blocks"][at]["controls"][key].as_f64()
        );
        assert_eq!(check["changes"][0]["value"].as_f64(), Some(v));
        assert!(qc.apply(&tone, preview["preview_id"].as_str()).is_err());
        assert!(qc.save(&tone).is_err());
        let applied = qc.apply(&tone, check["preview_id"].as_str())?;
        assert_eq!(applied["unchanged_outside_plan"], true);
        qc = Simulation::restore(&qc.snapshot()?)?;
        let noop = qc.apply(&Tone::parse(tone.yaml()?.as_bytes())?, None)?;
        assert_eq!(noop["request_count"], 0);
        assert_eq!(noop["revision"], applied["revision"]);
        assert_eq!(noop["working_sha256"], applied["working_sha256"]);
    }
    assert_eq!(qc.snapshot()?["revision"], 4);
    assert_eq!(qc.save(&tone)?["simulated_recall_matches"], true);
    assert!(qc.save(&tone).is_err());
    Ok(())
}

#[test]
fn every_advertised_cell_has_a_valid_empty_override_shape() -> Result<()> {
    for m in models::all().filter(|m| m.role == Role::Cell) {
        let doc = json!({"format":"rigzen.tone","version":1,"name":"A new tone","blocks":{"R1C4":{"id":m.id}}});
        let t =
            Tone::parse(&serde_json::to_vec(&doc)?).with_context(|| format!("model {}", m.id))?;
        assert_eq!(Simulation::default().apply(&t, None)?["insertions"], 1);
    }
    Ok(())
}

// Treat discovery as a contract. An assistant should be able to build
// and revise a tone using only advertised roles, keys, ranges and scopes.
#[test]
fn discovery_is_sufficient_to_author_shared_and_scene_values() -> Result<()> {
    let listing = discover(None, None)?;
    for summary in listing["models"].as_array().unwrap() {
        let id = summary["id"].as_u64().unwrap() as u32;
        let row = &discover(Some(id), None)?["models"][0];
        let at = match row["role"].as_str().unwrap() {
            "input" => "R1.input",
            "output" => "R1.output",
            "cell" => "R1C1",
            _ => panic!("unexpected tone role"),
        };
        for scope in ["shared", "scenes"] {
            let mut controls = json!({});
            for c in row["controls"].as_array().unwrap() {
                if c[scope] == true {
                    let bound = if scope == "scenes" { "max" } else { "min" };
                    let v = match c["domain"].get(bound) {
                        Some(v) => v.clone(),
                        None => json!(scope == "shared"),
                    };
                    controls[c["key"].as_str().unwrap()] =
                        if scope == "scenes" { json!({"C":v}) } else { v };
                }
            }
            let mut doc = json!({"format":"rigzen.tone","version":1,"name":"Open","blocks":{"R1C1":{"id":16005}}});
            if at == "R1C1" {
                let bypass = if scope == "scenes" && row["bypass"]["scenes"] == true {
                    json!({"C":true})
                } else {
                    json!(true)
                };
                doc["blocks"][at] = json!({"id":id,"controls":controls,"bypass":bypass});
            } else if controls != json!({}) {
                doc["lanes"][at] = controls.clone();
            }
            let t = Tone::parse(&serde_json::to_vec(&doc)?)
                .with_context(|| format!("advertised {scope} controls for QC model {id}"))?;
            // Parsing has exercised the sparse encoders. Read back the
            // projected settings without simulating a USB turn per key.
            let resolved = t.resolve(&simulation::placement(&t)?)?;
            let actual = t.values(&resolved);
            for (key, expected) in controls.as_object().unwrap() {
                let mut got = &actual[at]["controls"][key];
                let mut requested = expected;
                if scope == "scenes" {
                    got = &got["C"];
                    requested = &expected["C"];
                }
                assert_eq!(got, requested, "{id} {at} {scope} {key}");
            }
        }
    }
    Ok(())
}

#[test]
fn manual_knob_moves_are_preserved_until_explicitly_adopted() -> Result<()> {
    let base = example()?;
    let defaults = simulation::placement(&base)?;
    let manual = base.revise("R1C2", "BASS", None, json!(6.25))?;
    let working = manual.resolve(&defaults)?;
    let same = base.diff(Some(&base), &defaults, &working)?;
    assert_eq!(same.report["manual_changes"][0]["control"], "R1C2.BASS");
    assert!(same.steps.is_empty());
    assert!(same.save_ready().is_err());
    let louder = base.revise("R1C7", "LEVEL (dB)", None, json!(-0.5))?;
    let merged = louder.diff(Some(&base), &defaults, &working)?;
    assert_eq!(merged.steps.len(), 1);
    // The expected readback is built independently from the manually
    // edited definition, rather than replacing the original working grid.
    let expected = manual.revise("R1C7", "LEVEL (dB)", None, json!(-0.5))?;
    assert_eq!(
        merged.goal.encode()?,
        expected.resolve(&defaults)?.encode()?
    );
    let conflict =
        louder
            .revise("R1C2", "BASS", None, json!(2.0))?
            .diff(Some(&base), &defaults, &working)?;
    assert!(conflict.ready().is_err());
    assert_eq!(conflict.report["conflicts"][0]["control"], "R1C2.BASS");
    assert!(conflict.steps.is_empty());
    let adopted = manual.diff(Some(&base), &defaults, &working)?;
    adopted.save_ready()?;
    assert_eq!(adopted.report["pending_manual_changes"], json!([]));
    let mut tampered = working;
    tampered.rows[0].output_port = 16;
    assert!(base.diff(Some(&base), &defaults, &tampered).is_err());
    tampered.rows[0].output_port = 19;
    tampered.rows[0].cells[2].as_mut().unwrap().model.notify = Some(true);
    assert!(base.diff(Some(&base), &defaults, &tampered).is_err());
    Ok(())
}

#[test]
fn assigned_scene_delta_never_visits_unrelated_scenes_or_rebuilds() -> Result<()> {
    let base = Tone::parse(
        br#"{"format":"rigzen.tone","version":1,"name":"Wide",
        "blocks":{"R1C3":{"id":1183,"controls":{"BRIGHT":false}},
        "R3C4":{"id":16005,"controls":{"LEVEL (dB)":-5}}},
        "lanes":{"R3.output":{"VOLUME (dB)":-2}},"scenes":{"B":"Solo"}}"#,
    )?;
    let mut qc = Simulation::default();
    let first = qc.apply(&base, None)?;
    assert_eq!(first["insertions"], 2);
    let shifted = base.revise("R3C4", "LEVEL (dB)", Some('B'), json!(-2.0))?;
    let result = qc.apply(&shifted, None)?;
    assert_eq!(result["request_count"], 4, "{result}");
    assert_eq!(result["changes"][0]["operation"], "assign_scenes");
    let next = shifted.revise("R3C4", "LEVEL (dB)", Some('B'), json!(-1.0))?;
    let result = qc.apply(&next, None)?;
    assert_eq!(result["request_count"], 3);
    assert_eq!(result["changes"][0]["scene"], "B");
    assert_eq!(result["changes"][1]["scene"], "B");
    assert_eq!(result["changes"][2]["scene"], "A");
    assert!(qc.preview(&base).is_err());
    assert_eq!(qc.apply(&next, None)?["request_count"], 0);
    let bright = next.revise("R1C3", "BRIGHT", None, json!(true))?;
    assert_eq!(qc.apply(&bright, None)?["request_count"], 1);
    let lane = bright.revise("R3.output", "VOLUME (dB)", None, json!(-4))?;
    assert_eq!(qc.apply(&lane, None)?["request_count"], 1);
    assert!(qc.preview(&example()?).is_err());
    Ok(())
}

#[test]
fn previews_use_reenterable_display_values_while_preserving_native_precision() -> Result<()> {
    let mut qc = Simulation::default();
    let t = Tone::parse(br#"{"format":"rigzen.tone","version":1,"name":"Knobs",
        "blocks":{"R1C1":{"id":5005,"controls":{"ATTACK (ms)":16}},"R1C2":{"id":16005,"controls":{"LEVEL (dB)":-3}}}}"#)?;
    qc.apply(&t, None)?;
    let next = t.revise("R1C1", "ATTACK (ms)", None, json!(32))?.revise(
        "R1C2",
        "LEVEL (dB)",
        None,
        json!(0),
    )?;
    let edits = qc.apply(&next, None)?;
    assert_eq!(edits["changes"][0]["from"], 16.);
    assert_eq!(edits["changes"][0]["value"], 32.);
    assert_eq!(edits["changes"][1]["from"], -3.);
    assert_eq!(edits["changes"][1]["value"], 0.);
    let fine = next.revise("R1C1", "ATTACK (ms)", None, json!(32.0001))?;
    let delta = qc.preview(&fine)?;
    assert_eq!(delta["request_count"], 1);
    let reported = next.revise(
        "R1C1",
        "ATTACK (ms)",
        None,
        delta["changes"][0]["value"].clone(),
    )?;
    assert_eq!(
        qc.preview(&reported)?["projected_sha256"],
        delta["projected_sha256"]
    );
    Ok(())
}

#[test]
fn reject_bad_ranges_unknowns_selectors_and_unsafe_scope() -> Result<()> {
    let tone = example()?;
    for (at, key, v) in [
        ("R1C2", "GAIN", json!(11)),
        ("R1C2", "MID", json!("6")),
        ("R1C2", "GAIN (dB)", json!(3.5)),
        ("R1C5", "MIX (%)", json!(true)),
        ("R1C3", "IR SELECTOR [1]", json!("unknown")),
        ("R1C3", "LEVEL [2]", json!(0.2)),
        ("R1C3", "bad", json!(3)),
        ("R1C5", "bypass", json!(0)),
    ] {
        assert!(tone.revise(at, key, None, v).is_err(), "{at} {key}");
    }
    assert!(
        tone.revise("R1C5", "bypass", Some('H'), json!(true))
            .is_err()
    );
    for bad in [
        EXAMPLE.replace("id: 1139", "id: 1139\n    id: 1139"),
        EXAMPLE.replace("R1C2", "R2C1"),
        EXAMPLE.replace("GAIN: 3.2", "GAIN: .nan"),
        EXAMPLE.replace("Plate Lush", "Unknown"),
        EXAMPLE.replace("R1C7", "R1C9"),
        EXAMPLE.replace("Copper Bloom", "../../test"),
        EXAMPLE.replace("1139", "28000"),
        EXAMPLE.replace("1139", "777777"),
        EXAMPLE.replace("blocks:", "position: 0\nblocks:"),
        EXAMPLE.replace("GAIN: 3.2", "GAIN: null"),
        EXAMPLE.replace("blocks:", "midi: {}\nblocks:"),
    ] {
        assert!(Tone::parse(bad.as_bytes()).is_err(), "{bad}");
    }
    assert!(Tone::parse(br#"{"format":"rigzen.tone","version":1,"name":"X","blocks":{"R1C1":{"id":16005,"id":1139}}}"#).is_err());
    let fields = discover(Some(1139), None)?;
    assert!(
        fields["models"][0]["controls"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["key"] == "OUTPUT (dB)"
                && v["domain"]["min"] == -60.
                && v["shared"] == true)
    );
    Ok(())
}
