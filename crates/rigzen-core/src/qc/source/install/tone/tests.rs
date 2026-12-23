use super::*;

fn example() -> Result<Tone> {
    Tone::parse(EXAMPLE.as_bytes())
}

#[test]
fn the_simulated_player_can_move_the_same_knob_again_without_changing_the_accepted_tone()
-> Result<()> {
    let tone = example()?;
    let mut qc = Simulation::default();
    let turn = |q: &mut Simulation, v: f64| q.simulate_turn("R1C2", "GAIN", None, json!(v));
    assert!(turn(&mut qc, 4.1).is_err());
    qc.apply(&tone, None)?;
    let before = qc.status()?;
    let first = turn(&mut qc, 4.1)?;
    assert_eq!(first["definition_id"], before["definition_id"]);
    assert_eq!(first["device_access"], false);
    assert_ne!(first["working_sha256"], before["working_sha256"]);
    assert_eq!(first["pending_manual_changes"][0]["control"], "R1C2.GAIN");
    let once = qc.snapshot()?;
    let mut corrupt = once.clone();
    corrupt["manual_revision"]["yaml"] = json!(tone.yaml()?);
    assert!(Simulation::restore(&corrupt).is_err());
    let mut restored = Simulation::restore(&once)?;
    assert_eq!(turn(&mut restored, 4.1)?, first);
    let second = turn(&mut restored, 4.7)?;
    assert_ne!(second["working_sha256"], first["working_sha256"]);
    assert_eq!(second["definition"], before["definition"]);
    let two = restored.simulate_turn("R1C5", "MIX (%)", None, json!(19))?;
    assert_eq!(two["pending_manual_changes"].as_array().unwrap().len(), 2);
    let mut check = Simulation::restore(&restored.snapshot()?)?;
    let held = check.status()?;
    assert!(
        check
            .simulate_turn("R1C2", "GAIN", Some('E'), json!(4))
            .is_err()
    );
    assert!(turn(&mut check, 999.).is_err());
    assert_eq!(check.status()?, held);
    let single = turn(&mut check, 3.2)?;
    assert_eq!(
        single["pending_manual_changes"].as_array().unwrap().len(),
        1
    );
    let cleared = check.simulate_turn("R1C5", "MIX (%)", None, json!(12))?;
    assert_eq!(cleared["working_sha256"], before["working_sha256"]);
    assert!(cleared.get("manual_revision").is_none());
    assert_eq!(cleared["pending_manual_changes"], json!([]));
    Ok(())
}

#[test]
fn resolve_requires_exact_applied_tone_and_no_pending_knobs() -> Result<()> {
    let mut qc = Simulation::default();
    let tone = example()?;
    let id = tone.id()?;
    assert!(qc.resolve_sound(&id).is_err());
    let applied = qc.apply(&tone, None)?;
    assert!(qc.resolve_sound("wrong").is_err());
    let result = qc.resolve_sound(&id)?;
    assert!(result.yaml.is_some(), "{:?}", result.reconstruction);
    assert_eq!(
        result.reconstruction.native_sha256["qc"],
        applied["working_sha256"]
    );
    qc.simulate_turn("R1C2", "GAIN", None, json!(4.1))?;
    assert!(qc.resolve_sound(&id).is_err());
    Ok(())
}

#[test]
fn replacement_detects_changed_inherited_parameters_without_rebasing_the_sound() -> Result<()> {
    let tone = Tone::parse(
        br#"{"format":"rigzen.tone","version":1,"name":"Test","blocks":{"R1C1":{"id":1139}}}"#,
    )?;
    let mut qc = Simulation::default();
    let applied = qc.apply(&tone, None)?;
    let yaml = qc.resolve_sound(&tone.id()?)?.yaml.unwrap();
    let compare = |placement: &str| {
        crate::sound::rehearse_qc(yaml.as_bytes(), "new", None, Some(placement.as_bytes()))
    };
    let same = compare(&yaml)?;
    let changed = tone.revise("R1C1", "GAIN", None, json!(3.2))?;
    qc.apply(&changed, None)?;
    let fresh = qc.resolve_sound(&changed.id()?)?.yaml.unwrap();
    let drift = compare(&fresh)?;
    assert_eq!(
        same["defaults_comparison"]["presets"]["source"]["parameters_with_encoder"],
        0
    );
    assert_eq!(
        drift["defaults_comparison"]["presets"]["source"]["parameters_with_encoder"],
        1
    );
    assert_ne!(same["binding_id"], drift["binding_id"]);
    assert_eq!(same["revision"], drift["revision"]);
    assert_eq!(drift["qc_sha256"], applied["working_sha256"]);
    Ok(())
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
fn additions_are_sparse_on_the_same_route_and_never_replace_existing_blocks() -> Result<()> {
    let mut qc = Simulation::default();
    let t = Tone::parse(PARALLEL.as_bytes())?;
    let first = qc.apply(&t, None)?;
    let prev = qc.snapshot()?;
    for bad in [
        PARALLEL.replace("R4C2:", "R4C3: {id: 16005}\n  R4C5:"),
        PARALLEL
            .replace("id: 1139", "id: 1183")
            .replace("R1C1:", "R1C4: {id: 16005}\n  R1C1:"),
        PARALLEL
            .replace("merge: 6", "merge: 7")
            .replace("R1C1:", "R1C4: {id: 16005}\n  R1C1:"),
        PARALLEL.replace("R1C1:", "R1C4: {id: 16005, latch: C}\n  R1C1:"),
    ] {
        let bad = Tone::parse(bad.as_bytes())?;
        assert!(qc.apply(&bad, None).is_err());
        assert_eq!(prev, qc.snapshot()?);
    }
    let mut doc = serde_json::to_value(&t)?;
    doc["blocks"]["R3C7"] = json!({"id":16005});
    doc["blocks"]["R4C5"] = json!({"id":8012,"controls":{"MIX (%)":19}});
    let proposed = Tone::parse(&serde_json::to_vec(&doc)?)?.revise(
        "R3.mixer",
        "LEVEL B (dB)",
        None,
        json!(-6),
    )?;
    let p = qc.preview(&proposed)?;
    assert_eq!(p["working_sha256"], first["working_sha256"]);
    assert_eq!(p["insertions"], 2);
    assert_eq!(p["placement"].as_array().unwrap().len(), 2);
    assert_eq!(p["placement"][0]["row"], 3);
    assert_eq!(p["placement"][1]["column"], 6);
    assert_eq!(p["request_count"], 4);
    assert!(qc.apply(&proposed, first["preview_id"].as_str()).is_err());
    assert_eq!(prev, qc.snapshot()?);
    let applied = qc.apply(&proposed, p["preview_id"].as_str())?;
    assert_eq!(applied["preset_switches"], 0);
    assert_eq!(applied["rebuild"], false);
    assert_eq!(applied["revision"], 2);
    let mut restored = Simulation::restore(&qc.snapshot()?)?;
    assert_eq!(restored.apply(&proposed, None)?["request_count"], 0);
    let final_edit = proposed.revise("R4C5", "MIX (%)", None, json!(14))?;
    assert_eq!(restored.apply(&final_edit, None)?["request_count"], 1);
    assert_eq!(
        restored.save(&final_edit)?["simulated_recall_matches"],
        true
    );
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

#[test]
fn conditional_controls_use_named_switches_and_never_write_a_hidden_value() -> Result<()> {
    for (id, gate, key, next) in [
        (6012, "SYNC L", "DELAY TIME L (ms)", 360.),
        (6012, "SYNC R", "DELAY TIME R (ms)", 510.),
        (7024, "SYNC", "RATE (%)", 17.),
    ] {
        let fields = discover(Some(id), None)?;
        let spec = fields["models"][0]["controls"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["key"] == key)
            .unwrap();
        assert_eq!(spec["requires"]["control"], gate);
        assert_eq!(spec["requires"]["value"], false);
        assert_eq!(spec["scenes"], false);
        let doc =
            json!({"format":"rigzen.tone","version":1,"name":"Mode","blocks":{"R1C3":{"id":id}}});
        let bare = Tone::parse(&serde_json::to_vec(&doc)?)?;
        let sync = bare.revise("R1C3", gate, None, json!(true))?;
        let free = bare.revise("R1C3", key, None, json!(next))?;
        let normalized = serde_json::to_value(Tone::parse(free.yaml()?.as_bytes())?)?;
        assert_eq!(normalized["blocks"]["R1C3"]["controls"][gate], false);
        assert!(sync.revise("R1C3", key, None, json!(next)).is_err());
        let pair = |base: &Tone, first: &str, one: Value, second: &str, two: Value| {
            let changes = json!([{"at":"R1C3","control":first,"value":one},
                {"at":"R1C3","control":second,"value":two}]);
            let list = crate::source::Adjustment::parse_list(&serde_json::to_vec(&changes)?)?;
            base.revise_many(&list, &MicMap::default())
        };
        assert_eq!(
            pair(&sync, key, json!(next), gate, json!(false))?.id()?,
            free.id()?
        );
        assert_eq!(
            pair(&free, gate, json!(true), key, json!({"inherit":true}))?.id()?,
            sync.id()?
        );
        assert!(pair(&sync, key, json!(next), gate, json!(true)).is_err());
        assert!(
            free.revise("R1C3", gate, None, json!({"inherit":true}))
                .is_err()
        );
        assert!(bare.revise("R1C3", key, Some('B'), json!(next)).is_err());
        let mut qc = Simulation::default();
        qc.apply(&sync, None)?;
        let active = qc.apply(&free, None)?;
        assert_eq!(active["request_count"], 2);
        assert_eq!(active["changes"][0]["control"], gate);
        assert_eq!(active["changes"][1]["control"], key);
        assert_eq!(qc.apply(&free, None)?["request_count"], 0);
        let revised = free.revise("R1C3", key, None, json!(next + 1.))?;
        assert_eq!(qc.apply(&revised, None)?["request_count"], 1);
        let reset = qc.apply(&sync, None)?;
        assert_eq!(reset["request_count"], 2);
        assert_eq!(reset["changes"][0]["control"], key);
        assert_eq!(reset["changes"][1]["control"], gate);

        let defaults = simulation::placement(&bare)?;
        let mut manual = free.resolve(&defaults)?;
        let mode = sync.resolve(&defaults)?;
        for (n, p) in manual.rows[0].cells[2]
            .as_mut()
            .unwrap()
            .model
            .parameters
            .iter_mut()
            .enumerate()
        {
            if setting_key(id, n) == gate {
                p.values = mode.rows[0].cells[2].as_ref().unwrap().model.parameters[n]
                    .values
                    .clone();
            }
        }
        let held = free.diff(Some(&free), &defaults, &manual)?;
        assert!(held.steps.is_empty());
        assert!(held.save_ready().is_err());
        // A changed sync mode would invalidate the authored time.
        // Never return a suggestion that silently drops the time override.
        assert!(held.manual_revision(&free, &defaults, &manual).is_err());
        let conflict = revised.diff(Some(&free), &defaults, &manual)?;
        assert!(conflict.steps.is_empty());
        assert_eq!(
            conflict.report["conflicts"][0]["reason"],
            "required_mode_changed"
        );
        assert!(conflict.ready().is_err());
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
            "mixer" => "R3.mixer",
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
            for c in row["controls"].as_array().unwrap() {
                if c[scope] == true
                    && let Some(key) = c["requires"]["control"].as_str()
                {
                    controls[key] = c["requires"]["value"].clone();
                }
            }
            let mut doc = json!({"format":"rigzen.tone","version":1,"name":"Open","blocks":{"R1C1":{"id":16005}}});
            if at == "R3.mixer" {
                doc["parallel"] = json!({"split":2,"merge":6});
                doc["blocks"]["R3C2"] = json!({"id":1183});
                doc["blocks"]["R4C2"] = json!({"id":1181});
            }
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
    let proposed = same.manual_revision(&base, &defaults, &working)?;
    assert_eq!(proposed.id()?, manual.id()?);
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
    assert!(
        conflict
            .manual_revision(&base, &defaults, &working)
            .is_err()
    );
    assert!(merged.manual_revision(&base, &defaults, &working).is_err());
    let accepted = merged.goal.clone();
    let held = louder.diff(Some(&louder), &defaults, &accepted)?;
    let proposal = held.manual_revision(&louder, &defaults, &accepted)?;
    assert_eq!(proposal.id()?, expected.id()?);
    let stale = manual
        .revise("R1C2", "BASS", None, json!(7.1))?
        .resolve(&defaults)?;
    assert!(same.manual_revision(&base, &defaults, &stale).is_err());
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
fn scene_adjustments_restore_only_the_requested_insertion_value() -> Result<()> {
    use crate::source::Adjustment;
    let initial = example()?;
    let row = |scene, value| Adjustment {
        at: "R1C7".into(),
        control: "LEVEL (dB)".into(),
        scene,
        value,
    };
    let reset = json!({"inherit":true});
    let changes = |base: &Tone, edits: &[Adjustment]| base.revise_many(edits, &MicMap::default());
    let assigned = changes(
        &initial,
        &[row(Some('C'), json!(-3)), row(Some('D'), json!(-5))],
    )?;
    let mut sim = Simulation::default();
    sim.apply(&assigned, None)?;
    let expected = changes(&assigned, &[row(Some('D'), reset.clone())])?;
    let v = serde_json::to_value(&expected)?;
    let table = &v["blocks"]["R1C7"]["controls"]["LEVEL (dB)"];
    assert_eq!(table["A"].as_f64(), Some(-2.0));
    assert_eq!(table["C"].as_f64(), Some(-3.0));
    assert!(table.get("D").is_none());
    sim.apply(&expected, None)?;
    assert_eq!(sim.preview(&expected)?["request_count"], 0);
    let raw = sim.snapshot()?["working_sha256"].clone();
    let only=Tone::parse(b"format: rigzen.tone\nversion: 1\nname: Single\nblocks:\n  R1C7: {id: 16005, controls: {'LEVEL (dB)': {A: -2}}}\n")?;
    assert!(changes(&only, &[row(Some('A'), reset.clone())]).is_err());
    let left = changes(
        &only,
        &[row(Some('A'), reset.clone()), row(Some('D'), json!(-3))],
    )?;
    let right = changes(
        &only,
        &[row(Some('D'), json!(-3)), row(Some('A'), reset.clone())],
    )?;
    assert_eq!(left.id()?, right.id()?);
    for group in [
        vec![row(None, reset.clone())],
        vec![row(Some('D'), reset.clone())],
        vec![row(None, json!(-1)), row(Some('D'), json!(-3))],
        vec![row(Some('C'), json!(1)), row(Some('C'), json!(-4))],
        vec![row(Some('A'), json!(1)), row(Some('X'), json!(0))],
    ] {
        assert!(changes(&expected, &group).is_err());
    }
    assert_eq!(sim.snapshot()?["working_sha256"], raw);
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

const PARALLEL: &str = r#"format: rigzen.tone
version: 1
name: Branches
parallel: {split: 2, merge: 6}
blocks:
  R1C1: {id: 16005}
  R3C2: {id: 1183, controls: {GAIN: 2.5}}
  R3C4: {id: 12081}
  R4C2: {id: 1139, controls: {GAIN: 3.5}}
  R4C6: {id: 12025}
  R3C8: {id: 8012}
lanes:
  R3.mixer: {"LEVEL A (dB)": -2, "LEVEL B (dB)": -3}
"#;

#[test]
fn parallel_keeps_each_amp_blend_and_shared_effect_independent() -> Result<()> {
    let mut t = Tone::parse(PARALLEL.as_bytes())?;
    let data = t.check()?;
    assert_eq!(data["routing"], "linked_parallel");
    assert_eq!(data["branch_a"], json!(["R3C2", "R3C4"]));
    assert_eq!(data["branch_b"], json!(["R4C2", "R4C6"]));
    assert_eq!(data["common_input"], json!(["R1C1"]));
    assert_eq!(data["common_output"], json!(["R3C8"]));
    let mut qc = Simulation::default();
    let start = qc.apply(&t, None)?;
    let ops = start["placement"].as_array().unwrap();
    assert_eq!(ops[2]["operation"], "split");
    assert_eq!(ops[2]["points"], json!({"split":1,"mix":5}));
    assert_eq!(ops.last().unwrap()["column"], 7);
    for (at, key, next) in [
        ("R4C2", "GAIN", 4.),
        ("R3.mixer", "LEVEL B (dB)", -6.),
        ("R3C8", "MIX (%)", 12.),
    ] {
        t = t.revise(at, key, None, json!(next))?;
        let new = qc.apply(&t, None)?;
        assert_eq!(new["placement"], json!([]));
        assert_eq!(new["request_count"], 1);
        assert_eq!(new["changes"][0]["at"], at);
        assert_eq!(new["changes"][0]["control"], key);
        assert_eq!(new["unchanged_outside_plan"], true);
        qc = Simulation::restore(&qc.snapshot()?)?;
        assert_eq!(qc.apply(&t, None)?["request_count"], 0);
    }
    let prev = qc.snapshot()?;
    let rerouted = Tone::parse(PARALLEL.replace("merge: 6", "merge: 7").as_bytes())?;
    assert!(qc.apply(&rerouted, None).is_err());
    assert_eq!(prev, qc.snapshot()?);
    assert_eq!(qc.save(&t)?["simulated_recall_matches"], true);
    Ok(())
}

#[test]
fn manual_mix_is_preserved_and_an_empty_branch_stops_other_changes() -> Result<()> {
    let t = Tone::parse(PARALLEL.replace("  R1C1: {id: 16005}\n", "").as_bytes())?;
    let baseline = simulation::placement(&t)?;
    let manual = t.revise("R3.mixer", "LEVEL A (dB)", None, json!(-4))?;
    let mut actual = manual.resolve(&baseline)?;
    let gain = t.revise("R4C2", "GAIN", None, json!(5))?;
    let held = t.diff(Some(&t), &baseline, &actual)?;
    assert_eq!(
        held.manual_revision(&t, &baseline, &actual)?.id()?,
        manual.id()?
    );
    let merged = gain.diff(Some(&t), &baseline, &actual)?;
    assert_eq!(merged.steps.len(), 1);
    assert_eq!(
        merged.report["pending_manual_changes"][0]["control"],
        "R3.mixer.LEVEL A (dB)"
    );
    assert_eq!(
        merged.goal.encode()?,
        manual
            .revise("R4C2", "GAIN", None, json!(5))?
            .resolve(&baseline)?
            .encode()?
    );
    let conflict = gain
        .revise("R3.mixer", "LEVEL A (dB)", None, json!(-8))?
        .diff(Some(&t), &baseline, &actual)?;
    assert!(conflict.ready().is_err());
    assert!(conflict.steps.is_empty());
    for col in [1, 3] {
        actual.rows[2].cells[col].as_mut().unwrap().bypass = States::Shared(true);
    }
    assert!(gain.diff(Some(&t), &baseline, &actual).is_err());
    Ok(())
}

#[test]
fn parallel_rejects_wrong_span_empty_branches_and_unsafe_routes() -> Result<()> {
    for (old, new) in [
        ("split: 2", "split: 0"),
        ("split: 2", "split: 1"),
        ("merge: 6", "merge: 2"),
        ("merge: 6", "merge: 9"),
        ("R4C2", "R4C1"),
        ("R4C6", "R4C7"),
        ("R4C2", "R2C2"),
        ("R3.mixer", "R4.mixer"),
    ] {
        assert!(
            Tone::parse(PARALLEL.replace(old, new).as_bytes()).is_err(),
            "{new}"
        );
    }
    let upper_bypassed = PARALLEL
        .replace("id: 1183", "id: 1183, bypass: true")
        .replace("id: 12081", "id: 12081, bypass: true");
    assert!(Tone::parse(upper_bypassed.as_bytes()).is_err());
    let t = Tone::parse(PARALLEL.as_bytes())?;
    let mut baseline = simulation::placement(&t)?;
    let old = t.resolve(&baseline)?;
    let mut moved = old.clone();
    moved.rows[2].split_points[0].mix = 6;
    assert!(t.diff(Some(&t), &baseline, &moved).is_err());
    baseline.rows[2].split_points[0].mix = 6;
    assert!(t.resolve(&baseline).is_err());
    Ok(())
}
