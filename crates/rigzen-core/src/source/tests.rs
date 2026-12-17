use super::*;
use crate::{h90::source::tests::program, qc::source::tests::grid};

const LOAD: Load = Load {
    channel: 6,
    slot: 1,
    first_pc: 0,
};
const MANUAL: Manual = Manual {
    slot: 12,
    scene: 'F',
};

fn draft() -> Source {
    Source::draft(
        Some(&grid()),
        Some(&program(false, None)),
        Some(&program(true, Some(42))),
        Some(LOAD),
        Some(MANUAL),
    )
    .unwrap()
}

#[test]
fn firmware_review_checks_both_roles_and_respects_single_device_sources() {
    let target = crate::firmware::Target::default();
    let mut candidate = target.clone();
    candidate.h90 = "2.0.4-beta".to_string();
    let session = draft().session(false).unwrap();
    let assessment = session.compatibility(&candidate);
    assert!(assessment.require_supported().is_err());
    let value = json!(assessment);
    let gaps = value["blockers"].as_array().unwrap();
    assert!(gaps.contains(&json!("h90.unsupported_h90_firmware")));
    assert!(gaps.contains(&json!("manual_h90.unsupported_h90_firmware")));
    let source = Source::draft(None, Some(&program(false, None)), None, None, None).unwrap();
    let mut h90_only = target;
    h90_only.coros = "4.2.0".to_owned();
    source
        .session(false)
        .unwrap()
        .compatibility(&h90_only)
        .require_supported()
        .unwrap();
}

fn compile(v: &Value) -> Result<Built> {
    Source::parse(&serde_json::to_vec(v)?)?.build()
}

#[test]
fn reconstruct_pairing_from_json_alone_with_a_sparse_program_change_zero() {
    let mut input: Value = serde_json::from_slice(&draft().json().unwrap()).unwrap();
    input["qc"]["midi"]["on_load"]["5"]
        .as_object_mut()
        .unwrap()
        .remove("param3");
    let rebuilt = compile(&input).unwrap();
    let report = &rebuilt.report;
    assert_eq!(report["hardware_ready"], false);
    assert_eq!(report["pairings"]["program_change"], 0);
    assert_eq!(report["pairings"]["midi_index"], 5);
    assert_eq!(report["pairings"]["default_scene"], "C");
    assert_eq!(report["pairings"]["manual"]["scene"], "F");
    assert_eq!(
        report["qc"]["coverage"]["protected_controls"]["R1C4.param[5]"]["reason"],
        "unresolved_LOG_SKEW"
    );
    assert_eq!(
        report["h90"]["assignments"]["A.mmix.midi_cc"]["status"],
        "absent"
    );
    assert_eq!(
        report["manual_h90"]["assignments"]["A.mmix.midi_cc"]["cc"],
        42
    );
    assert_eq!(rebuilt.files["qc-offline.pb"], grid());
    assert_eq!(rebuilt.files["h90-offline.pgm90"], program(false, None));
    assert_eq!(
        rebuilt.files["manual-h90-offline.pgm90"],
        program(true, Some(42))
    );
    input["qc"]["midi"]["on_load"] = json!({});
    assert!(compile(&input).is_err());
}

#[test]
fn only_declared_recipe_values_can_change_and_other_material_is_preserved() {
    let original = draft();
    let before = original.build().unwrap();
    let mut input = serde_json::to_value(original).unwrap();
    input["qc"]["rows"][0]["cells"][0]["model"]["parameters"][2]["values"]["scenes"]["D"] =
        json!(5.);
    input["manual_h90"]["a"]["algorithm"]["controls"]["dcay"] = json!(2.375);
    let after = compile(&input).unwrap();
    assert_eq!(
        after.files["h90-offline.pgm90"],
        before.files["h90-offline.pgm90"]
    );
    assert_ne!(
        after.files["manual-h90-offline.pgm90"],
        before.files["manual-h90-offline.pgm90"]
    );
    assert_ne!(after.files["qc-offline.pb"], before.files["qc-offline.pb"]);
    let again = Source::draft(
        Some(&after.files["qc-offline.pb"]),
        Some(&after.files["h90-offline.pgm90"]),
        Some(&after.files["manual-h90-offline.pgm90"]),
        Some(LOAD),
        Some(MANUAL),
    )
    .unwrap();
    let round = &after.report["qc"]["rounding"];
    assert_eq!(round.as_array().unwrap().len(), 1);
    assert_eq!(round[0]["address"], "R1C1.param[2]");
    assert_eq!(round[0]["scene"], "D");
    assert_eq!(round[0]["requested"], 5.);
    let readback = round[0]["reconstructed"].as_f64().unwrap();
    assert!((readback - 5.).abs() < 1e-6);
    assert_eq!(((readback - 1.) / 9.) as f32, 4.0_f32 / 9.);
    input["qc"]["rows"][0]["cells"][0]["model"]["parameters"][2]["values"]["scenes"]["D"] =
        json!(readback);
    assert_eq!(serde_json::to_value(again).unwrap(), input);
}

#[test]
fn reject_conflicting_roles_unproven_edits_missing_scenes_and_dangling_dependencies() {
    let original = serde_json::to_value(draft()).unwrap();
    for (pointer, value) in [
        ("/pairings/on_preset_load/channel", json!(1)),
        ("/pairings/on_preset_load/first_pc", json!(1)),
        ("/pairings/manual/slot", json!(1)),
        ("/pairings/manual/scene", json!("X")),
        ("/manual_h90", Value::Null),
        ("/dependencies/qc/models", json!([])),
        (
            "/qc/rows/0/cells/0/model/parameters/2/values/scenes",
            json!({"D":3.}),
        ),
        (
            "/qc/rows/0/cells/0/model/parameters/1/values/scenes/A",
            json!(true),
        ),
        (
            "/qc/rows/0/cells/3/model/parameters/5/values/shared/float_value",
            json!(0.5),
        ),
        ("/qc/rows/0/cells/0/bypass/scenes/B", json!(true)),
        (
            "/qc/rows/0/cells/0/model/parameters/0/values/shared",
            json!(1000.),
        ),
        ("/h90/a/algorithm/controls/dcay", json!(-1)),
        ("/h90/a/algorithm/assignments/1/start", json!(0.5)),
        ("/manual_h90/routing", json!("series")),
    ] {
        let mut modified = original.clone();
        let field = modified.pointer_mut(pointer).unwrap();
        assert_ne!(*field, value, "{pointer}");
        *field = value;
        assert!(compile(&modified).is_err(), "accepted {pointer}");
    }
}

#[test]
fn reject_duplicate_nested_keys_and_unknown_native_fields_in_source_only() {
    let doc = serde_json::to_string(&draft()).unwrap();
    for (field, replacement) in [
        (r#""dcay":"#, r#""dcay":5,"dc\u0061y":"#),
        (r#""param3":"#, r#""param_3":0,"param3":"#),
        (r#""on_load":{"5":"#, r#""on_load":{"05":"#),
    ] {
        let changed = doc.replacen(field, replacement, 1);
        assert_ne!(doc, changed);
        assert!(
            Source::parse(changed.as_bytes()).is_err(),
            "accepted {field}"
        );
    }
}

#[test]
fn source_review_guards_manual_program_and_preserves_every_other_setting() {
    use crate::recipe::Recipe;
    let session = draft().session(true).unwrap();
    let mut recipe = Recipe::focused(session.rig(), Some("A"), None).unwrap();
    let controls = &mut recipe.h90.as_mut().unwrap().controls;
    let decay = controls.iter_mut().find(|s| s.address == "A.dcay").unwrap();
    decay.value = 2.375;
    let mix = controls.iter_mut().find(|s| s.address == "A.mmix").unwrap();
    mix.base = 99.;
    mix.value = 99.;
    let plan = session.plan(&recipe).unwrap();
    assert_eq!(plan["changes"], 1);
    assert_eq!(plan["conflicts"], 0);
    assert_eq!(plan["can_apply"], true);
    assert_eq!(plan["source"]["selected_h90"], "manual_h90");
    assert_eq!(plan["differences"][0]["status"], "preserve_manual");
    let id = plan["plan_id"].as_str().unwrap();
    let output = session.apply(&recipe, id).unwrap();
    let mut expected: Value = serde_json::from_slice(&draft().json().unwrap()).unwrap();
    expected["manual_h90"]["a"]["algorithm"]["controls"]["dcay"] = json!(2.375);
    assert_eq!(serde_json::from_slice::<Value>(&output).unwrap(), expected);
    let applied = Source::parse(&output).unwrap().session(true).unwrap();
    let replay = applied.plan(&recipe).unwrap();
    assert_eq!(replay["can_apply"], false);
    assert!(applied.apply(&recipe, id).is_err());
    assert!(
        applied
            .apply(&recipe, replay["plan_id"].as_str().unwrap())
            .is_err()
    );
    let controls = &mut recipe.h90.as_mut().unwrap().controls;
    let mix = controls.iter_mut().find(|s| s.address == "A.mmix").unwrap();
    mix.value = 19.;
    let conflicted = session.plan(&recipe).unwrap();
    assert_eq!(conflicted["conflicts"], 1);
    assert_eq!(conflicted["can_apply"], false);
    assert!(
        session
            .apply(&recipe, conflicted["plan_id"].as_str().unwrap())
            .is_err()
    );
}

#[test]
fn qc_recipe_is_bound_to_both_programs_selection_and_exact_requested_change() {
    use crate::recipe::Recipe;
    let session = draft().session(false).unwrap();
    let mut recipe = Recipe::focused(session.rig(), Some("R1C1"), Some('D')).unwrap();
    assert_eq!(recipe.qc.as_ref().unwrap().controls.len(), 1);
    recipe.qc.as_mut().unwrap().controls[0].value = 5.;
    let review = session.plan(&recipe).unwrap();
    let id = review["plan_id"].as_str().unwrap();
    assert_eq!(review["rounding"][0]["scene"], "D");
    let bytes = session.apply(&recipe, id).unwrap();
    let mut expected: Value = serde_json::from_slice(&draft().json().unwrap()).unwrap();
    expected["qc"]["rows"][0]["cells"][0]["model"]["parameters"][2]["values"]["scenes"]["D"] =
        json!(5.);
    assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), expected);
    assert!(draft().session(true).unwrap().apply(&recipe, id).is_err());
    let mut other = serde_json::to_value(draft()).unwrap();
    other["manual_h90"]["a"]["algorithm"]["controls"]["dcay"] = json!(7.);
    let stale = Source::parse(&serde_json::to_vec(&other).unwrap())
        .unwrap()
        .session(false)
        .unwrap();
    assert!(stale.apply(&recipe, id).is_err());
    recipe.qc.as_mut().unwrap().controls[0].value = 6.;
    assert!(session.apply(&recipe, id).is_err());
    recipe.qc.as_mut().unwrap().controls[0].address = "R1C1.param[1]".into();
    assert!(session.plan(&recipe).is_err());
    assert!(
        Source::draft(Some(&grid()), None, None, None, None)
            .unwrap()
            .session(true)
            .is_err()
    );
}

#[test]
fn file_comparison_checks_every_role_and_distinguishes_missing_zero_and_absent() {
    let source = draft();
    let mut q = grid();
    let mut h = program(false, None);
    let alt = program(true, Some(42));
    q.extend([0x1a, 1, b'x']);
    let matched = source
        .compare_files(Some(&q), Some(&h), Some(&alt))
        .unwrap();
    assert_eq!(matched["settings_match"], true);
    assert_eq!(matched["save_verified"], false);
    assert_eq!(matched["recall_cause_verified"], false);
    assert!(source.compare_files(Some(&q), Some(&h), None).is_err());
    assert!(
        source
            .compare_files(Some(&q), Some(&[1, 2]), Some(&alt))
            .is_err()
    );
    let swapped = source
        .compare_files(Some(&q), Some(&alt), Some(&h))
        .unwrap();
    assert_eq!(swapped["sections"]["qc"]["settings_match"], true);
    assert_eq!(swapped["sections"]["h90"]["settings_match"], false);
    assert_eq!(swapped["sections"]["manual_h90"]["settings_match"], false);
    h = program(false, Some(0));
    let mismatch = source
        .compare_files(Some(&q), Some(&h), Some(&alt))
        .unwrap();
    assert_eq!(mismatch["difference_count"], 1);
    assert_eq!(mismatch["differences"][0]["kind"], "unexpected");
    assert_eq!(mismatch["differences"][0]["observed"]["cc"], 0);
    let mut no_message = qc::source::Definition::read(&q).unwrap();
    no_message.midi.on_load.clear();
    let silent = source
        .compare_files(
            Some(&no_message.encode().unwrap()),
            Some(&program(false, None)),
            Some(&alt),
        )
        .unwrap();
    assert_eq!(silent["difference_count"], 1);
    assert_eq!(silent["differences"][0]["path"], "/qc/midi/on_load/5");
    assert_eq!(silent["differences"][0]["kind"], "missing");
    assert_eq!(silent["differences"][0]["expected"]["param3"], 0);
}

#[test]
fn readiness_propagates_only_the_uncreatable_role_and_finds_renamed_programs() -> Result<()> {
    let mut files = members();
    for key in ["main.json", "other.json"] {
        let raw = crate::qc::source::tests::install_grid(key);
        files.insert(
            key,
            Source::draft(Some(&raw), None, None, None, None)?.json()?,
        );
    }
    let installer =
        Installer::collection(&serde_json::to_vec(&index())?, &Default::default(), |n| {
            files.remove(n).context("missing member")
        })?;
    let mut observed = crate::h90::source::Definition::read(&program(false, None))?;
    observed.name = "Different".into();
    let (saved, _) = crate::h90::install::load_evidence(7, &observed.encode()?)?;
    let review = installer.readiness(None, Some(&saved), None)?;
    assert_eq!(review["summary"]["h90_creation_blocked"], 1);
    assert_eq!(
        review["presets"]["main"]["blocked_h90_creations"],
        json!([12])
    );
    assert_eq!(
        review["presets"]["other"]["blocked_h90_creations"],
        json!([])
    );
    let primary = &review["programs"]["1"];
    assert_eq!(primary["used_by"].as_array().unwrap().len(), 2);
    assert_eq!(
        primary["saved_comparison"]["settings_matches"],
        json!([{"slot":7,"title_changed":true}])
    );
    // The other program and the simulated existing one both use parallel
    // Room. A changed CC mapping must prevent a settings match.
    assert_eq!(
        review["programs"]["12"]["saved_comparison"]["settings_matches"],
        json!([])
    );
    let main = &review["presets"]["main"];
    assert_eq!(main["pairings"]["program_change"], 0);
    assert!(
        main["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s == "qc_install_needs_one_bank_free_pc_at_index_zero")
    );
    assert!(main["blockers"].as_array().unwrap().len() >= 2);
    assert!(
        !main["must_match_observed_defaults"]["parameter_values"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(review["device_write_allowed"], false);
    assert!(review.get("plan_id").is_none());
    Ok(())
}

#[test]
fn rehearsal_reloads_every_preset_and_both_pairings_including_shared_zero_pc() -> Result<()> {
    let i = serde_json::to_vec(&index())?;
    let mut files = members();
    for key in ["main.json", "other.json"] {
        let raw = crate::qc::source::tests::install_grid(key);
        let d = Source::draft(Some(&raw), None, None, None, None)?;
        let mut v = serde_json::to_value(d)?;
        v["qc"]["midi"]["on_load"]["5"]
            .as_object_mut()
            .unwrap()
            .remove("param3");
        files.insert(key, serde_json::to_vec(&v)?);
    }
    let r = Installer::collection(&i, &Default::default(), |n| {
        files.remove(n).context("extra dependency")
    })?;
    ensure!(files.is_empty());
    let done = r.rehearse(None)?;
    assert_eq!(done.report["simulation"]["qc_creates"], 2);
    assert_eq!(done.report["simulation"]["h90_imports"], 2);
    assert_eq!(done.files.len(), 6);
    assert_eq!(done.report["hardware_ready"], false);
    let item = &done.report["qc"]["main"];
    assert_eq!(item["pairings"]["on_preset_load"]["program_change"], 0);
    assert_eq!(item["pairings"]["on_preset_load"]["slot"], 1);
    assert_eq!(item["pairings"]["manual"]["scene"], "F");
    assert_eq!(item["pairings"]["manual"]["slot"], 12);
    assert_eq!(
        done.report["qc"]["other"]["pairings"]["on_preset_load"]["slot"],
        1
    );
    assert_eq!(done.files, r.rehearse(None)?.files);
    assert!(r.rehearse(Some(0)).is_err());
    Ok(())
}

#[test]
fn selected_rehearsals_pin_all_sources_and_shared_users_in_both_review_modes() -> Result<()> {
    let files = |suffix: &str| -> Result<_> {
        let mut files = members();
        for key in ["main.json", "other.json"] {
            let name = if key == "main.json" {
                key.to_string()
            } else {
                format!("{key}{suffix}")
            };
            let raw = crate::qc::source::tests::install_grid(&name);
            files.insert(
                key,
                Source::draft(Some(&raw), None, None, None, None)?.json()?,
            );
        }
        Ok(files)
    };
    let review = |suffix: &str, manual| -> Result<_> {
        let inputs = files(suffix)?;
        let index = serde_json::to_vec(&index())?;
        let session = Session::from_collection("collection.json", &index, "main", manual, |k| {
            Ok(inputs[k].clone())
        })?;
        session.installer(&Default::default(), None)?.rehearse(None)
    };
    let a = review("", false)?;
    assert_eq!(
        a.report["collection_selection"]["on_preset_load"]["shared"],
        true
    );
    assert_eq!(a.report["collection_selection"]["manual"]["slot"], 12);
    assert_eq!(a.report["simulation"]["h90_imports"], 2);
    assert_eq!(a.report, review("", true)?.report);
    let revised = review("changed", false)?;
    assert_eq!(a.files, revised.files);
    assert_ne!(a.report["rehearsal_id"], revised.report["rehearsal_id"]);
    Ok(())
}

#[test]
fn isolated_sources_load_from_the_minimal_members_without_a_fallback() -> Result<()> {
    let mut originals = members();
    let mut all = index();
    all["programs"]
        .as_array_mut()
        .unwrap()
        .push(json!({"slot":31,"file":"unused.json"}));
    originals.insert("unused.json", originals["second.json"].clone());
    for (name, n, slots) in [("main", 4, json!([1, 12])), ("other", 3, json!([1]))] {
        let session =
            Session::from_collection("set.json", &serde_json::to_vec(&all)?, name, false, |k| {
                Ok(originals[k].clone())
            })?;
        let output = session.isolate()?;
        assert_eq!(output.report["program_slots"], slots);
        assert_eq!(output.report["pairings"]["program_change"], 0);
        assert_eq!(
            output.report["definition_sha256"],
            session.info()["definition_sha256"]
        );
        let mut files = output.files;
        assert_eq!(files.len(), n);
        assert!(!files.contains_key("unused.json"));
        assert_eq!(files.contains_key("other.json"), name == "other");
        assert_eq!(files.contains_key("second.json"), name == "main");
        let smaller = files.remove("set.json").unwrap();
        for (k, v) in &files {
            assert_eq!(&originals[k.as_str()], v);
        }
        let isolated =
            Session::from_collection("set.json", &smaller, name, false, |k| Ok(files[k].clone()))?;
        assert_eq!(
            session.info()["definition_sha256"],
            isolated.info()["definition_sha256"]
        );
        assert_eq!(isolated.isolate()?.report["excluded_members"], 0);
        files.remove("first.json");
        assert!(
            Session::from_collection("set.json", &smaller, name, false, |k| files
                .get(k)
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("missing")))
            .is_err()
        );
    }
    Ok(())
}

#[test]
fn trial_origin_verifies_the_full_pairing_without_unrelated_member_files() -> Result<()> {
    let mut sources = members();
    for file in ["main.json", "other.json"] {
        let raw = crate::qc::source::tests::install_grid(file);
        sources.insert(
            file,
            Source::draft(Some(&raw), None, None, None, None)?.json()?,
        );
    }
    let original = Session::from_collection(
        "list.json",
        &serde_json::to_vec(&index())?,
        "main",
        false,
        |k| Ok(sources[k].clone()),
    )?;
    let trial = original.trial("Music", (27, "Load"), Some((30, "Manual")))?;
    let reopen = |files: &BTreeMap<String, Vec<u8>>| -> Result<Installer> {
        Session::from_collection(
            "collection.json",
            &files["collection.json"],
            "trial",
            false,
            |k| Ok(files[k].clone()),
        )?
        .installer(&Default::default(), None)
    };
    let selected = reopen(&trial.files)?;
    let proof = selected.trial_origin(&original)?;
    assert_eq!(proof["original_pairings"]["program_change"], 0);
    assert_eq!(proof["trial_pairings"]["program_change"], 26);
    assert_eq!(proof["isolated_member_files"].as_object().unwrap().len(), 4);
    assert!(proof["isolated_member_files"].get("other.json").is_none());
    assert_eq!(proof["compiled_without_unrelated_members"], true);
    let mut changed = trial.files.clone();
    let mut edited: Value = serde_json::from_slice(&changed["collection.json"])?;
    edited["presets"]["trial"]["manual"]["scene"] = json!("E");
    changed.insert("collection.json".into(), serde_json::to_vec(&edited)?);
    assert!(reopen(&changed)?.trial_origin(&original).is_err());
    let different = Session::from_collection(
        "list.json",
        &serde_json::to_vec(&index())?,
        "main",
        false,
        |k| {
            if k == "second.json" {
                Source::draft(None, Some(&program(false, None)), None, None, None)?.json()
            } else {
                Ok(sources[k].clone())
            }
        },
    )?;
    assert!(selected.trial_origin(&different).is_err());
    Ok(())
}

#[test]
fn paired_trial_is_detached_preserves_shared_users_and_checks_every_declared_role() -> Result<()> {
    let mut inputs = members();
    for name in ["main.json", "other.json"] {
        let raw = crate::qc::source::tests::install_grid(name);
        inputs.insert(
            name,
            Source::draft(Some(&raw), None, None, None, None)?.json()?,
        );
    }
    let mut index = index();
    index["programs"]
        .as_array_mut()
        .unwrap()
        .push(json!({"slot":42,"file":"unused.json"}));
    inputs.insert("unused.json", inputs["second.json"].clone());
    let session = Session::from_collection(
        "index.json",
        &serde_json::to_vec(&index)?,
        "main",
        false,
        |k| Ok(inputs[k].clone()),
    )?;
    let old = session.info();
    let make = |slot, other| session.trial("Detached QC", (slot, "Detached load"), other);
    let valid = Some((99, "Detached manual"));
    let prepared = make(23, valid)?;
    assert_eq!(prepared.files.len(), 4);
    assert_eq!(prepared.report["original_pairings"]["program_change"], 0);
    assert_eq!(prepared.report["trial_pairings"]["program_change"], 22);
    assert_eq!(prepared.report["trial_pairings"]["manual"]["scene"], "F");
    assert_eq!(prepared.report["trial_pairings"]["manual"]["slot"], 99);
    assert_eq!(session.info(), old);
    drop(inputs);
    let fresh = Installer::collection(
        &prepared.files["collection.json"],
        &Default::default(),
        |k| Ok(prepared.files[k].clone()),
    )?;
    let run = fresh.rehearse(None)?;
    assert_eq!(run.report["rehearsal_id"], prepared.report["rehearsal_id"]);
    assert_eq!(
        run.report["qc"]["trial"]["pairings"]["on_preset_load"]["slot"],
        23
    );
    for duplicate in [0, 1, 12, 42, 99, 100] {
        assert!(make(duplicate, valid).is_err());
    }
    assert!(make(22, None).is_err());
    assert!(make(22, Some((70, "detached LOAD"))).is_err());
    assert!(make(22, Some((70, "INIT Program"))).is_err());
    assert!(session.trial("CON", (22, "First"), valid).is_err());
    Ok(())
}

#[test]
fn installer_checks_profiles_and_requires_a_slot_only_for_standalone_h90() -> Result<()> {
    let h = Source::draft(None, Some(&program(false, None)), None, None, None)?;
    assert!(Installer::source(&h, &Default::default(), None).is_err());
    assert!(Installer::source(&h, &Default::default(), Some(100)).is_err());
    let new = crate::firmware::Target {
        h90: "2.0.4-beta".into(),
        ..Default::default()
    };
    assert!(Installer::source(&h, &new, Some(1)).is_err());
    let ok = Installer::source(&h, &Default::default(), Some(99))?.rehearse(None)?;
    assert_eq!(ok.report["simulation"]["h90_imports"], 1);
    assert_eq!(ok.report["simulation"]["qc_creates"], 0);
    assert!(Installer::source(&draft(), &Default::default(), None).is_err());
    Ok(())
}

fn index() -> Value {
    json!({
        "format":"rigzen.collection","version":1,"channel":6,"first_pc":0,
        "programs":[{"slot":1,"file":"first.json"},{"slot":12,"file":"second.json"}],
        "presets":{
            "main":{"file":"main.json","on_load_slot":1,"manual":{"slot":12,"scene":"F"}},
            "other":{"file":"other.json","on_load_slot":1}
        }
    })
}

fn members() -> BTreeMap<&'static str, Vec<u8>> {
    let mut preset =
        serde_json::to_value(Source::draft(Some(&grid()), None, None, None, None).unwrap())
            .unwrap();
    // A sparse PC zero must still select the program at the base slot.
    preset["qc"]["midi"]["on_load"]["5"]
        .as_object_mut()
        .unwrap()
        .remove("param3");
    let preset = serde_json::to_vec(&preset).unwrap();
    let h90 = |v: &[u8]| {
        Source::draft(None, Some(v), None, None, None)
            .unwrap()
            .json()
            .unwrap()
    };
    BTreeMap::from([
        ("main.json", preset.clone()),
        ("other.json", preset),
        ("first.json", h90(&program(false, None))),
        ("second.json", h90(&program(true, Some(42)))),
    ])
}

#[test]
fn collection_shares_one_program_and_assembles_exactly_the_independent_rig() {
    let mut files = members();
    let index = serde_json::to_vec(&index()).unwrap();
    let review = resolve_collection(&index, Some("main"), |name| {
        files.remove(name).context("absent or loaded twice")
    })
    .unwrap();
    assert!(files.is_empty());
    assert_eq!(review.report["hardware_ready"], false);
    let slots = &review.report["programs"];
    assert_eq!(slots["1"]["shared"], true);
    assert_eq!(
        slots["1"]["users"],
        json!([
            {"preset":"main","role":"on_preset_load","scene":"C","program_change":0},
            {"preset":"other","role":"on_preset_load","scene":"C","program_change":0}
        ])
    );
    assert_eq!(slots["12"]["shared"], false);
    assert_eq!(
        slots["12"]["users"],
        json!([{"preset":"main","role":"manual","scene":"F"}])
    );
    let selected = review.selected.unwrap();
    assert_eq!(selected.json().unwrap(), draft().json().unwrap());
    assert_eq!(
        review.report["presets"]["main"]["definition_sha256"],
        selected.build().unwrap().report["definition_sha256"]
    );
    let mut files = members();
    let mut first: Value = serde_json::from_slice(&files["first.json"]).unwrap();
    first["h90"]["a"]["algorithm"]["controls"]["dcay"] = json!(2.375);
    files.insert("first.json", serde_json::to_vec(&first).unwrap());
    let changed = resolve_collection(&index, None, |name| Ok(files[name].clone())).unwrap();
    for key in ["main", "other"] {
        assert_ne!(
            changed.report["presets"][key]["definition_sha256"],
            review.report["presets"][key]["definition_sha256"]
        );
    }
    assert_eq!(changed.report["programs"]["12"], slots["12"]);
}

#[test]
fn collection_rejects_unsafe_paths_ambiguous_roles_and_broken_unselected_sources() {
    for name in [
        "../escape.json",
        "/root.json",
        "x:y.json",
        "sub\\other.json",
        ".json",
        "NUL.json",
        "lpt1.json",
        "FIRST.json",
        "input.pb",
    ] {
        let mut input = index();
        input["presets"]["other"]["file"] = json!(name);
        assert!(
            resolve_collection(&serde_json::to_vec(&input).unwrap(), None, |_| panic!(
                "should reject before opening files"
            ))
            .is_err(),
            "{name}"
        );
    }
    let mut files = members();
    for (pointer, invalid) in [
        ("/programs/1/slot", json!(1)),
        ("/presets/main/manual/slot", json!(1)),
        ("/presets/main/manual/slot", json!(11)),
        ("/presets/other/on_load_slot", json!(null)),
        ("/presets/other/on_load_slot", json!(12)),
        ("/presets/main/manual/scene", json!("Q")),
        ("/first_pc", json!(1)),
        ("/channel", json!(0)),
    ] {
        let mut input = index();
        *input.pointer_mut(pointer).unwrap() = invalid;
        assert!(
            resolve_collection(&serde_json::to_vec(&input).unwrap(), Some("main"), |name| {
                Ok(files[name].clone())
            })
            .is_err(),
            "{pointer}"
        );
    }
    let index = serde_json::to_vec(&index()).unwrap();
    for bad in [
        draft().json().unwrap(),
        files["first.json"].clone(),
        b"{}".to_vec(),
    ] {
        files.insert("other.json", bad);
        assert!(resolve_collection(&index, Some("main"), |name| Ok(files[name].clone())).is_err());
    }
    let duplicate = String::from_utf8(index)
        .unwrap()
        .replace("\"other\":", "\"other\":{},\"other\":");
    assert!(resolve_collection(duplicate.as_bytes(), None, |_| panic!("unexpected load")).is_err());
}

#[test]
fn state_changes_rebuild_only_the_reviewed_scene_and_preserve_assignments_and_programs() {
    let before = draft();
    let old = before.build().unwrap();
    // Compare serialized definitions. to_value widens native f32s differently.
    let mut expected: Value = serde_json::from_slice(&before.json().unwrap()).unwrap();
    let session = before.session(false).unwrap();
    assert_eq!(
        session.qc_patch(None).unwrap()["coverage"]["scene_state_proposals"],
        json!(["R1C1.bypass", "R1C1.param[1]"])
    );
    let proposal = session.scene_states(Some("R1C1"), Some('b')).unwrap();
    let mut doc: Value = serde_json::from_slice(&proposal).unwrap();
    assert_eq!(doc["format"], "rigzen.scene-states");
    assert_eq!(
        doc["controls"],
        json!([
            {"address":"R1C1.bypass","model":1181,"control":"BYPASS","scene":"B","base":false,"value":false},
            {"address":"R1C1.param[1]","model":1181,"control":"BRIGHT","scene":"B","base":true,"value":true}
        ])
    );
    let no_changes = session.plan_document(&proposal).unwrap();
    assert_eq!(no_changes["unchanged"], 2);
    assert_eq!(no_changes["can_apply"], false);
    assert!(
        session
            .apply_document(&proposal, no_changes["plan_id"].as_str().unwrap())
            .is_err()
    );
    doc["controls"][0]["value"] = json!(true);
    doc["controls"][1]["value"] = json!(false);
    let edit = serde_json::to_vec(&doc).unwrap();
    let plan = session.plan_document(&edit).unwrap();
    assert_eq!(plan["changes"], 2);
    assert_eq!(plan["can_apply"], true);
    let id = plan["plan_id"].as_str().unwrap();
    let bytes = session.apply_document(&edit, id).unwrap();
    let actual: Value = serde_json::from_slice(&bytes).unwrap();
    expected["qc"]["rows"][0]["cells"][0]["bypass"]["scenes"]["B"] = json!(true);
    expected["qc"]["rows"][0]["cells"][0]["model"]["parameters"][1]["values"]["scenes"]["B"] =
        json!(false);
    assert_ne!(actual["protected_sha256"], expected["protected_sha256"]);
    expected["protected_sha256"] = actual["protected_sha256"].clone();
    assert_eq!(actual, expected);
    let after = Source::parse(&bytes).unwrap();
    let rebuilt = after.build().unwrap();
    assert_eq!(
        rebuilt.report["definition_sha256"],
        plan["result_definition_sha256"]
    );
    for name in ["h90-offline.pgm90", "manual-h90-offline.pgm90"] {
        assert_eq!(old.files[name], rebuilt.files[name]);
    }
    let report = draft()
        .compare_files(
            Some(&rebuilt.files["qc-offline.pb"]),
            Some(&rebuilt.files["h90-offline.pgm90"]),
            Some(&rebuilt.files["manual-h90-offline.pgm90"]),
        )
        .unwrap();
    assert_eq!(report["difference_count"], 2);
    assert!(after.session(false).unwrap().plan_document(&edit).is_err());
    assert!(
        draft()
            .session(true)
            .unwrap()
            .apply_document(&edit, id)
            .is_err()
    );
    doc["controls"].as_array_mut().unwrap().pop();
    assert!(
        session
            .apply_document(&serde_json::to_vec(&doc).unwrap(), id)
            .is_err()
    );
}

#[test]
fn state_proposals_reject_unassigned_controls_guessed_values_and_unreviewed_fields() {
    let session = draft().session(false).unwrap();
    for (block, scene) in [(Some("R1C4"), None), (Some("R1"), None), (None, Some('Z'))] {
        assert!(session.scene_states(block, scene).is_err());
    }
    let draft = session.scene_states(None, None).unwrap();
    let original: Value = serde_json::from_slice(&draft).unwrap();
    assert_eq!(original["controls"].as_array().unwrap().len(), 16);
    assert!(crate::recipe::Recipe::parse(&draft).is_err());
    for (pointer, change) in [
        ("/controls/0/address", json!("R1C1.param[2]")),
        ("/controls/0/address", json!("R1C4.bypass")),
        ("/controls/0/model", json!(1183)),
        ("/controls/0/base", json!(false)),
        ("/controls/0/control", json!("FAT")),
        ("/controls/0/scene", json!("D")),
        ("/controls/0/value", json!(1)),
        ("/definition_sha256", json!("other")),
        ("/version", json!(2)),
    ] {
        let mut doc = original.clone();
        let field = doc.pointer_mut(pointer).unwrap();
        assert_ne!(*field, change);
        *field = change;
        assert!(
            session
                .plan_document(&serde_json::to_vec(&doc).unwrap())
                .is_err(),
            "{pointer}"
        );
    }
    let mut doc = original.clone();
    doc["controls"][0]["scene_mode"] = json!(false);
    assert!(
        session
            .plan_document(&serde_json::to_vec(&doc).unwrap())
            .is_err()
    );
    let repeated = String::from_utf8(draft)
        .unwrap()
        .replace("\"value\":", "\"value\":false,\"value\":");
    assert!(session.plan_document(repeated.as_bytes()).is_err());
}

#[test]
fn reviewed_room_performance_is_bound_to_the_program_role_and_stored_twice() {
    fn session(manual: bool) -> Session {
        Source::draft(
            Some(&grid()),
            Some(&program(false, None)),
            Some(&program(true, Some(20))),
            Some(LOAD),
            Some(MANUAL),
        )
        .unwrap()
        .session(manual)
        .unwrap()
    }
    let primary = session(false);
    let scope = primary.h90_patch().unwrap();
    assert_eq!(
        scope["coverage"]["performance_proposals"],
        json!(["A.dcay.hot_switch", "routing"])
    );
    assert_eq!(
        scope["h90"]["assignments"]["A.mmix.midi_cc"]["status"],
        "absent"
    );
    let selected = session(true);
    let mut proposal: Value =
        serde_json::from_slice(&selected.h90_performance(None).unwrap()).unwrap();
    assert_eq!(proposal["program"], "manual_h90");
    assert_eq!(proposal["controls"]["routing"]["base"], "parallel");
    assert_eq!(
        proposal["controls"]["A.mmix.midi_cc"]["value"],
        json!({"cc":20})
    );
    proposal["controls"]["A.mmix.midi_cc"]["value"] = json!({"cc":21});
    proposal["controls"]["routing"]["value"] = json!("series");
    proposal["controls"]["A.dcay.hot_switch"]["value"] = json!({"normalized_end":0.5625});
    let bytes = serde_json::to_vec(&proposal).unwrap();
    assert!(primary.plan_document(&bytes).is_err());
    let plan = selected.plan_document(&bytes).unwrap();
    assert_eq!(plan["changes"], 3);
    let id = plan["plan_id"].as_str().unwrap();
    let result = selected.apply_document(&bytes, id).unwrap();
    let source = Source::parse(&result).unwrap();
    let rebuilt = source.build().unwrap();
    assert_eq!(rebuilt.files["qc-offline.pb"], grid());
    assert_eq!(rebuilt.files["h90-offline.pgm90"], program(false, None));
    let manual = &rebuilt.report["manual_h90"];
    assert_eq!(manual["routing"]["value"], "series");
    assert_eq!(manual["assignments"]["A.mmix.midi_cc"]["cc"], 21);
    assert_eq!(
        manual["assignments"]["A.mmix.midi_cc"]["raw_endpoints"],
        json!([0., 1.])
    );
    assert_eq!(
        manual["assignments"]["A.dcay.hot_switch"]["raw_endpoints"],
        json!([0., 0.5625])
    );
    let decoded = crate::h90::parse(&rebuilt.files["manual-h90-offline.pgm90"]).unwrap();
    let alg = &decoded.algorithm_data[&'A'];
    assert_eq!(alg["dcay_hot_switch"], 0.5625);
    assert_eq!(alg["diff_start_exp"], 0.875);
    assert_eq!(alg["diff_end_exp"], 0);
    assert!(source.session(true).unwrap().plan_document(&bytes).is_err());
    proposal["controls"]["routing"]["value"] = json!("parallel");
    assert!(
        selected
            .apply_document(&serde_json::to_vec(&proposal).unwrap(), id)
            .is_err()
    );
}

#[test]
fn spring_and_rotary_assignments_keep_independent_ranges_and_can_add_mix() {
    for pair in [false, true] {
        let native = crate::h90::source::tests::effects(pair);
        let session = Source::draft(None, Some(&native), None, None, None)
            .unwrap()
            .session(false)
            .unwrap();
        let draft = session.h90_performance(None).unwrap();
        let mut doc: Value = serde_json::from_slice(&draft).unwrap();
        assert_eq!(session.plan_document(&draft).unwrap()["can_apply"], false);
        assert!(doc["controls"].get("routing").is_none());
        let (mix, speed, hot) = if pair {
            ("A.mmis.midi_cc", "B.tspd.expression", "B.tint.hot_switch")
        } else {
            ("A.mmix.midi_cc", "A.tspd.expression", "A.tint.hot_switch")
        };
        assert_eq!(doc["controls"][mix], json!({"base":null,"value":null}));
        doc["controls"][mix]["value"] = json!({"cc":20,"start":0.625,"end":0.125});
        doc["controls"][speed]["value"] = json!({"start":0.2,"end":0.5});
        doc["controls"][hot]["value"] = json!({"normalized_end":0.75});
        if pair {
            doc["controls"]["A.rspd.expression"]["value"] = json!({"start":0.25,"end":0.625});
            doc["controls"]["A.hspd.expression"]["value"] = json!({"start":0.75,"end":0.5});
        }
        let bytes = serde_json::to_vec(&doc).unwrap();
        let plan = session.plan_document(&bytes).unwrap();
        assert_eq!(plan["changes"], if pair { 5 } else { 3 });
        let output = session
            .apply_document(&bytes, plan["plan_id"].as_str().unwrap())
            .unwrap();
        let built = Source::parse(&output).unwrap().build().unwrap();
        let assignments = &built.report["h90"]["assignments"];
        assert_eq!(assignments[mix]["cc"], 20);
        assert_eq!(assignments[mix]["raw_endpoints"], json!([0.625, 0.125]));
        assert_eq!(assignments[speed]["raw_endpoints"], json!([0.2_f32, 0.5]));
        assert_eq!(assignments[hot]["raw_endpoints"], json!([0., 0.75]));
        if pair {
            assert_eq!(
                assignments["A.rspd.expression"]["raw_endpoints"],
                json!([0.25, 0.625])
            );
            assert_eq!(
                assignments["A.hspd.expression"]["raw_endpoints"],
                json!([0.75, 0.5])
            );
            assert_eq!(assignments["B.tspd.expression"]["source_code"], 1);
        }
    }
}

#[test]
fn performance_edits_cannot_guess_mappings_or_erase_other_settings() {
    let s = Source::draft(None, Some(&program(false, Some(21))), None, None, None)
        .unwrap()
        .session(false)
        .unwrap();
    let old: Value = serde_json::from_slice(&s.h90_performance(None).unwrap()).unwrap();
    assert!(s.h90_performance(Some("B")).is_err());
    for (key, v) in [
        ("routing", json!("unknown")),
        ("A.mmix.midi_cc", json!({"cc":128})),
        ("A.mmix.midi_cc", json!({"cc":0})),
        ("A.mmix.midi_cc", json!({"cc":20,"start":0.5,"end":1})),
        ("A.mmix.midi_cc", json!([20])),
        ("A.mmix.midi_cc", Value::Null),
        ("A.dcay.hot_switch", json!({"normalized_end":-0.01})),
        ("A.dcay.hot_switch", json!({"normalized_end":1.1})),
        (
            "A.dcay.hot_switch",
            json!({"normalized_end":0.75,"hot_switch":1}),
        ),
        ("A.diff.expression", json!({"start":1,"end":0})),
        ("B.mmix.midi_cc", json!({"cc":21})),
    ] {
        let mut next = old.clone();
        if next["controls"].get(key).is_none() {
            next["controls"][key] = json!({"base":null})
        }
        next["controls"][key]["value"] = v;
        assert!(
            s.plan_document(&serde_json::to_vec(&next).unwrap())
                .is_err(),
            "{key}"
        );
    }
    for cc in [None, Some(0), Some(42)] {
        let s = Source::draft(None, Some(&program(false, cc)), None, None, None)
            .unwrap()
            .session(false)
            .unwrap();
        let doc: Value = serde_json::from_slice(&s.h90_performance(None).unwrap()).unwrap();
        assert!(doc["controls"].get("A.mmix.midi_cc").is_none());
    }
}

#[test]
fn new_mix_assignments_require_complete_distinct_evidence() {
    let native = crate::h90::source::tests::effects(true);
    let s = Source::draft(None, Some(&native), None, None, None)
        .unwrap()
        .session(false)
        .unwrap();
    let mut draft: Value = serde_json::from_slice(&s.h90_performance(Some("A")).unwrap()).unwrap();
    assert_eq!(draft["controls"].as_object().unwrap().len(), 3);
    assert!(draft["controls"].get("B.tspd.expression").is_none());
    for value in [
        json!({"cc":20,"start":0}),
        json!({"cc":20,"start":0,"end":1.01}),
        json!({"cc":42,"start":0,"end":1}),
        json!({"cc":20,"start":false,"end":1}),
    ] {
        draft["controls"]["A.mmis.midi_cc"]["value"] = value;
        assert!(
            s.plan_document(&serde_json::to_vec(&draft).unwrap())
                .is_err()
        );
    }
    draft["controls"]["A.mmis.midi_cc"]["value"] = json!({"cc":20,"start":0,"end":1});
    let proposal = serde_json::to_vec(&draft).unwrap();
    let plan = s.plan_document(&proposal).unwrap();
    let changed = s
        .apply_document(&proposal, plan["plan_id"].as_str().unwrap())
        .unwrap();
    let next = Source::parse(&changed).unwrap().session(false).unwrap();
    let mut again: Value =
        serde_json::from_slice(&next.h90_performance(Some("A")).unwrap()).unwrap();
    let m = &mut again["controls"]["A.mmis.midi_cc"];
    assert_eq!(m["base"], json!({"cc":20,"start":0.,"end":1.}));
    m["value"]["cc"] = json!(21);
    let update = serde_json::to_vec(&again).unwrap();
    assert_eq!(next.plan_document(&update).unwrap()["changes"], 1);
    again["controls"]["A.mmis.midi_cc"]["value"] = Value::Null;
    assert!(
        next.plan_document(&serde_json::to_vec(&again).unwrap())
            .is_err()
    );
    let dup = String::from_utf8(update)
        .unwrap()
        .replace("\"cc\":21", "\"cc\":20,\"cc\":21");
    assert!(next.plan_document(dup.as_bytes()).is_err());
}

#[test]
fn a_collection_build_emits_one_copy_per_shared_program_and_nothing_else() {
    let mut data = members();
    let mut input = index();
    input["presets"]["../unsafe/key"] = input["presets"]["other"].take();
    input["presets"].as_object_mut().unwrap().remove("other");
    let index = serde_json::to_vec(&input).unwrap();
    let checked = resolve_collection(&index, None, |name| {
        data.remove(name).context("unexpected file")
    })
    .unwrap();
    let report = checked.report;
    assert_eq!(report["candidate_count"], 4);
    assert_eq!(report["programs"]["1"]["shared"], true);
    assert_eq!(checked.files.len(), 4);
    assert_eq!(checked.files["qc-001-offline.pb"], grid());
    assert_eq!(checked.files["qc-002-offline.pb"], grid());
    assert_eq!(checked.files["h90-01-offline.pgm90"], program(false, None));
    assert_eq!(
        checked.files["h90-12-offline.pgm90"],
        program(true, Some(42))
    );
    let a = &report["presets"]["../unsafe/key"]["candidate"];
    assert_eq!(a["file"], "qc-001-offline.pb");
    assert_eq!(a["sha256"], crate::digest(&grid()));
    assert_eq!(
        a["scene_state_proposals"],
        json!(["R1C1.bypass", "R1C1.param[1]"])
    );
    assert_eq!(a["rounding_count"], 0);
    assert_eq!(
        report["programs"]["1"]["candidate"]["performance_proposals"],
        json!(["A.dcay.hot_switch", "routing"])
    );
    let blockers = report["blockers"].as_array().unwrap();
    assert!(blockers.contains(&json!("device_midi_channel_and_playlist_mapping")));
    assert!(!blockers.contains(&json!("external_preset_load_target")));
    let mut files = members();
    input["presets"]["main"]["manual"]["scene"] = json!("D");
    let altered = resolve_collection(&serde_json::to_vec(&input).unwrap(), None, |name| {
        Ok(files.remove(name).unwrap())
    })
    .unwrap();
    assert_eq!(altered.files, checked.files);
    assert_ne!(
        report["collection_sha256"],
        altered.report["collection_sha256"]
    );
}

fn open_set(manual: bool, files: &BTreeMap<&str, Vec<u8>>) -> Session {
    Session::from_collection(
        "index.json",
        &serde_json::to_vec(&index()).unwrap(),
        "main",
        manual,
        |name| Ok(files[name].clone()),
    )
    .unwrap()
}

#[test]
fn shared_mix_review_names_every_affected_preset_and_preserves_untouched_documents() {
    let original = members();
    let session = open_set(false, &original);
    assert_eq!(
        session.info()["collection"]["on_preset_load"]["shared"],
        true
    );
    let mut recipe = crate::recipe::Recipe::focused(session.rig(), Some("A"), None).unwrap();
    recipe
        .h90
        .as_mut()
        .unwrap()
        .controls
        .iter_mut()
        .find(|row| row.address == "A.mmix")
        .unwrap()
        .value = 33.;
    let bytes = recipe.yaml().unwrap();
    let plan = session.plan_document(bytes.as_bytes()).unwrap();
    assert_eq!(session.plan(&recipe).unwrap(), plan);
    let revision = &plan["collection_revision"];
    assert_eq!(revision["affected_presets"], json!(["main", "other"]));
    assert_eq!(revision["affected_program_slots"], json!([1]));
    assert_eq!(revision["changed_files"], json!(["first.json"]));
    let id = plan["plan_id"].as_str().unwrap();
    assert!(session.apply_document(bytes.as_bytes(), id).is_err());
    let Revision::Collection { files, review } =
        session.apply_revision(bytes.as_bytes(), id).unwrap()
    else {
        panic!()
    };
    assert_eq!(review, *revision);
    assert_eq!(files.len(), 5);
    assert_ne!(files["first.json"], original["first.json"]);
    for path in ["main.json", "other.json", "second.json"] {
        assert_eq!(files[path], original[path]);
    }
    assert_eq!(files["index.json"], serde_json::to_vec(&index()).unwrap());
    let after = resolve_collection(&files["index.json"], Some("other"), |path| {
        Ok(files[path].clone())
    })
    .unwrap();
    assert_eq!(
        after.report["collection_sha256"],
        revision["collection_sha256"]
    );
    let rebuilt = after.selected.unwrap().build().unwrap();
    let alg = crate::h90::parse(&rebuilt.files["h90-offline.pgm90"])
        .unwrap()
        .algorithm_data;
    assert_eq!(alg[&'A']["mmix"], 33.);
    let mut altered = members();
    altered.get_mut("other.json").unwrap().push(b' ');
    let stale = open_set(false, &altered);
    assert_ne!(
        stale.info()["collection"]["input_sha256"],
        session.info()["collection"]["input_sha256"]
    );
    assert!(stale.apply_revision(bytes.as_bytes(), id).is_err());
    assert!(
        open_set(true, &original)
            .apply_revision(bytes.as_bytes(), id)
            .is_err()
    );
    assert!(
        draft()
            .session(false)
            .unwrap()
            .apply_revision(bytes.as_bytes(), id)
            .is_err()
    );
}

#[test]
fn stomp_move_rejects_stale_tampered_or_unsupported_group_proposals() -> Result<()> {
    let session = draft().session(false)?;
    for (a, b) in [(0, 0), (1, 0), (0, 8), (8, 2)] {
        assert!(session.move_stomp(a, b).is_err());
    }
    let proposal = session.move_stomp(0, 5)?;
    let review = session.plan_document(&proposal)?;
    let id = review["plan_id"].as_str().unwrap();
    assert_eq!(review["reverse_grid_match"], true);
    assert_eq!(review["device_write_allowed"], false);
    assert!(
        session
            .apply_document(&session.move_stomp(0, 4)?, id)
            .is_err()
    );
    assert!(
        draft()
            .session(true)?
            .apply_document(&proposal, id)
            .is_err()
    );
    for path in [
        "/group/momentary",
        "/group/label",
        "/group/assignments/0/role",
        "/group/assignments/0/bypass",
        "/definition_sha256",
    ] {
        let mut altered: Value = serde_json::from_slice(&proposal)?;
        *altered.pointer_mut(path).unwrap() = json!(null);
        assert!(
            session
                .plan_document(&serde_json::to_vec(&altered)?)
                .is_err()
        );
    }
    let revised = session.apply_document(&proposal, id)?;
    let after = Source::parse(&revised)?.session(false)?;
    assert!(after.plan_document(&proposal).is_err());
    let back = after.move_stomp(5, 0)?;
    let reverse = after.plan_document(&back)?;
    assert_eq!(
        after.apply_document(&back, reverse["plan_id"].as_str().unwrap())?,
        draft().json()?
    );
    Ok(())
}

#[test]
fn collection_only_rewrites_the_member_containing_the_selected_control() {
    let original = members();
    let session = open_set(true, &original);
    let mut scene: Value =
        serde_json::from_slice(&session.scene_states(None, Some('D')).unwrap()).unwrap();
    scene["controls"][0]["value"] = json!(false);
    let mut program: Value =
        serde_json::from_slice(&session.h90_performance(None).unwrap()).unwrap();
    program["controls"]["routing"]["value"] = json!("series");
    for (doc, changed, slots) in [
        (scene, "main.json", json!([])),
        (
            serde_json::from_slice(&session.move_stomp(0, 6).unwrap()).unwrap(),
            "main.json",
            json!([]),
        ),
        (program, "second.json", json!([12])),
    ] {
        let intent = serde_json::to_vec(&doc).unwrap();
        let plan = session.plan_document(&intent).unwrap();
        let id = plan["plan_id"].as_str().unwrap();
        let Revision::Collection { files, review } = session.apply_revision(&intent, id).unwrap()
        else {
            panic!()
        };
        assert_eq!(review["affected_presets"], json!(["main"]));
        assert_eq!(review["affected_program_slots"], slots);
        assert_eq!(review["changed_files"], json!([changed]));
        for (&name, bytes) in &original {
            assert_eq!(files[name] != *bytes, name == changed);
        }
        let verified = resolve_collection(&files["index.json"], Some("main"), |name| {
            Ok(files[name].clone())
        })
        .unwrap();
        assert_eq!(
            verified.report["presets"]["main"]["definition_sha256"],
            plan["result_definition_sha256"]
        );
        assert_eq!(
            verified.report["collection_sha256"],
            review["collection_sha256"]
        );
    }
}

fn apply_remap(session: &Session, to: u8) -> (Value, BTreeMap<String, Vec<u8>>) {
    let proposal = session.remap_slot(to).unwrap();
    let plan = session.plan_document(&proposal).unwrap();
    let id = plan["plan_id"].as_str().unwrap();
    let Revision::Collection { files, review } = session.apply_revision(&proposal, id).unwrap()
    else {
        panic!()
    };
    assert_eq!(review, plan["collection_revision"]);
    assert_eq!(plan["physical_slot_checked"], false);
    assert_eq!(plan["hardware_ready"], false);
    (plan, files)
}

#[test]
fn remap_shared_on_load_and_back_preserves_active_zero_at_sparse_index() {
    let original = members();
    let session = open_set(false, &original);
    let (plan, changed) = apply_remap(&session, 15);
    assert_eq!(plan["changes"], 2);
    let revision = &plan["collection_revision"];
    assert_eq!(revision["affected_presets"], json!(["main", "other"]));
    assert_eq!(revision["affected_program_slots"], json!([1, 15]));
    assert_eq!(
        revision["changed_files"],
        json!(["index.json", "main.json", "other.json"])
    );
    for (name, bytes) in original {
        if name == "first.json" || name == "second.json" {
            assert_eq!(changed[name], bytes);
        } else {
            let mut expected = Source::parse(&bytes).unwrap();
            expected
                .qc
                .as_mut()
                .unwrap()
                .midi
                .on_load
                .get_mut(&5)
                .unwrap()
                .param3 = 14;
            expected.protected_sha256 = expected.protected().unwrap();
            assert_eq!(changed[name], expected.json().unwrap());
        }
    }
    let revised =
        Session::from_collection("index.json", &changed["index.json"], "other", false, |n| {
            Ok(changed[n].clone())
        })
        .unwrap();
    assert_eq!(revised.info()["pairings"]["program_change"], 14);
    let (back, files) = apply_remap(&revised, 1);
    assert_eq!(back["differences"][0]["old_pc"], 14);
    assert_eq!(back["differences"][0]["new_pc"], 0);
    let restored =
        resolve_collection(&files["index.json"], Some("main"), |n| Ok(files[n].clone())).unwrap();
    assert_eq!(
        restored.report["collection_sha256"],
        session.info()["collection"]["collection_sha256"]
    );
    let pair = restored.selected.unwrap().build().unwrap();
    assert_eq!(pair.files["qc-offline.pb"], grid());
    assert_eq!(pair.report["pairings"]["program_change"], 0);
    assert_eq!(pair.report["pairings"]["midi_index"], 5);
}

#[test]
fn remap_only_manual_program_leaves_all_device_definitions_identical() {
    let original = members();
    let (plan, files) = apply_remap(&open_set(true, &original), 7);
    assert_eq!(plan["changes"], 1);
    assert_eq!(plan["differences"][0]["preset_midi_changed"], false);
    assert_eq!(
        plan["collection_revision"]["affected_program_slots"],
        json!([7, 12])
    );
    assert_eq!(
        plan["collection_revision"]["affected_presets"],
        json!(["main"])
    );
    for (n, bytes) in original {
        assert_eq!(files[n], bytes);
    }
    let mut expected = index();
    expected["presets"]["main"]["manual"]["slot"] = json!(7);
    expected["programs"][1]["slot"] = json!(7);
    assert_eq!(
        serde_json::from_slice::<Value>(&files["index.json"]).unwrap(),
        expected
    );
}

#[test]
fn remap_refuses_bad_bindings_collisions_ambiguous_edits_and_program_overflow() {
    let mut orig = members();
    let session = open_set(false, &orig);
    for slot in [0, 1, 12, 100, 255] {
        assert!(session.remap_slot(slot).is_err());
    }
    let recipe = session.remap_slot(2).unwrap();
    assert!(
        draft()
            .session(false)
            .unwrap()
            .plan_document(&recipe)
            .is_err()
    );
    assert!(open_set(true, &orig).plan_document(&recipe).is_err());
    let mut doc: Value = serde_json::from_slice(&recipe).unwrap();
    let plan = session.plan_document(&recipe).unwrap();
    doc["to"] = json!(3);
    assert!(
        session
            .apply_revision(
                &serde_json::to_vec(&doc).unwrap(),
                plan["plan_id"].as_str().unwrap()
            )
            .is_err()
    );
    for (k, v) in [
        ("device", json!("ignored")),
        ("from", json!(12)),
        ("preset", json!("other")),
        ("version", json!(2)),
        ("to", json!(12)),
    ] {
        let mut bad = doc.clone();
        bad[k] = v;
        assert!(
            session
                .plan_document(&serde_json::to_vec(&bad).unwrap())
                .is_err(),
            "{k}"
        );
    }
    orig.get_mut("second.json").unwrap().push(b' ');
    assert!(open_set(false, &orig).plan_document(&recipe).is_err());

    // Select the program via a manual reference while another preset
    // triggers it automatically. The on-load MIDI limit still applies.
    let mut idx = index();
    idx["first_pc"] = json!(115);
    idx["presets"]["other"]["on_load_slot"] = json!(12);
    for (n, pc) in [("main.json", 115), ("other.json", 126)] {
        let mut s = Source::parse(&orig[n]).unwrap();
        s.qc.as_mut()
            .unwrap()
            .midi
            .on_load
            .get_mut(&5)
            .unwrap()
            .param3 = pc;
        s.protected_sha256 = s.protected().unwrap();
        orig.insert(n, s.json().unwrap());
    }
    let manual = Session::from_collection(
        "index.json",
        &serde_json::to_vec(&idx).unwrap(),
        "main",
        true,
        |name| Ok(orig[name].clone()),
    )
    .unwrap();
    assert!(manual.remap_slot(14).is_err());
    let (plan, files) = apply_remap(&manual, 13);
    assert_eq!(plan["differences"][0]["role"], "manual");
    assert_eq!(plan["differences"][1]["new_pc"], 127);
    assert_eq!(files["main.json"], orig["main.json"]);
    assert_ne!(files["other.json"], orig["other.json"]);
}

fn set_snapshot(index: &Value, files: &BTreeMap<&str, Vec<u8>>) -> RevisionSnapshot {
    RevisionSnapshot::collection(
        &serde_json::to_vec(index).unwrap(),
        |n| Ok(files[n].clone()),
    )
    .unwrap()
}

#[test]
fn diff_separates_a_manual_pairing_from_a_program_move_and_a_shared_control() {
    let files = members();
    let before = set_snapshot(&index(), &files);
    let mut intent = index();
    intent["presets"]["main"]["manual"]["scene"] = json!("H");
    let scene = before.diff(&set_snapshot(&intent, &files)).unwrap();
    assert_eq!(
        scene["differences"],
        json!([{"path":"/index/presets/main/pairings/manual/scene",
        "before":"F","after":"H","kind":"changed"}])
    );
    assert_eq!(
        scene["collection_changes"]["affected_presets"],
        json!(["main"])
    );
    assert_eq!(scene["collection_changes"]["changed_members"], json!([]));
    assert_eq!(scene["definition_match"], false);
    assert_eq!(scene["mapping_match"], false);
    assert_eq!(scene["candidate_contents_match"], true);
    assert_eq!(scene["candidates_by_target_match"], true);
    assert_eq!(scene["hardware_ready"], false);
    let (_, moved) = apply_remap(&open_set(true, &files), 8);
    let other =
        RevisionSnapshot::collection(&moved["index.json"], |n| Ok(moved[n].clone())).unwrap();
    let slots = before.diff(&other).unwrap();
    assert_eq!(slots["candidate_contents_match"], true);
    assert_eq!(slots["candidates_by_target_match"], false);
    assert_eq!(
        slots["collection_changes"]["affected_program_slots"],
        json!([8, 12])
    );
    assert_eq!(slots["difference_count"], 3);

    let mut edited = files.clone();
    let mut patch: Value = serde_json::from_slice(&files["first.json"]).unwrap();
    patch["h90"]["a"]["algorithm"]["controls"]["dcay"] = json!(3.125);
    edited.insert("first.json", serde_json::to_vec(&patch).unwrap());
    let control = before.diff(&set_snapshot(&index(), &edited)).unwrap();
    assert_eq!(control["difference_count"], 1);
    assert_eq!(
        control["differences"][0]["path"],
        "/members/first.json/h90/a/algorithm/controls/dcay"
    );
    assert_eq!(
        control["collection_changes"]["affected_presets"],
        json!(["main", "other"])
    );
    assert_eq!(
        control["collection_changes"]["changed_members"],
        json!(["first.json"])
    );
    assert_eq!(control["mapping_match"], true);
    assert_eq!(control["candidate_contents_match"], false);
}

#[test]
fn diff_ignores_spelling_and_program_order_but_checks_every_member_and_reference() {
    let mut files = members();
    let a = set_snapshot(&index(), &files);
    let mut index = index();
    index["programs"].as_array_mut().unwrap().reverse();
    let canonical = Source::parse(&files["main.json"]).unwrap().json().unwrap();
    assert_ne!(canonical, files["main.json"]);
    files.insert("main.json", canonical);
    let same = a.diff(&set_snapshot(&index, &files)).unwrap();
    assert_eq!(same["definition_match"], true);
    assert_eq!(same["difference_count"], 0);
    assert_eq!(same["before"], same["after"]);
    let other = index["presets"]
        .as_object_mut()
        .unwrap()
        .remove("other")
        .unwrap();
    index["presets"]["a/b~c"] = other;
    let renamed = a.diff(&set_snapshot(&index, &files)).unwrap();
    assert_eq!(renamed["definition_match"], false);
    assert_eq!(renamed["candidate_contents_match"], true);
    assert_eq!(renamed["candidates_by_target_match"], false);
    assert_eq!(renamed["differences"][0]["path"], "/index/presets/a~1b~0c");
    assert_eq!(renamed["differences"][0]["kind"], "added");
    let mut smaller = index.clone();
    smaller["presets"].as_object_mut().unwrap().remove("a/b~c");
    let b = set_snapshot(&smaller, &files);
    let fewer = a.diff(&b).unwrap();
    assert_eq!(fewer["candidate_contents_match"], false);
    assert_eq!(
        fewer["collection_changes"]["removed_members"],
        json!(["other.json"])
    );
    assert_eq!(
        b.diff(&a).unwrap()["collection_changes"]["added_members"],
        json!(["other.json"])
    );
    files.insert("other.json", b"{}".to_vec());
    assert!(
        RevisionSnapshot::collection(&serde_json::to_vec(&index).unwrap(), |n| Ok(
            files[n].clone()
        ))
        .is_err()
    );
}

#[test]
fn standalone_diff_includes_manual_intent_and_protected_scene_or_assignment_evidence() {
    let original = draft();
    let before = RevisionSnapshot::source(original.json().unwrap()).unwrap();
    let mut after = draft();
    after
        .pairings
        .as_mut()
        .unwrap()
        .manual
        .as_mut()
        .unwrap()
        .scene = 'G';
    after.protected_sha256 = after.protected().unwrap();
    let diff = before
        .diff(&RevisionSnapshot::source(after.json().unwrap()).unwrap())
        .unwrap();
    assert_eq!(diff["difference_count"], 1);
    assert_eq!(diff["differences"][0]["path"], "/pairings/manual/scene");
    assert_eq!(diff["mapping_match"], false);
    assert_eq!(diff["candidate_contents_match"], true);
    assert_eq!(diff["candidates_by_target_match"], true);
    let session = original.session(false).unwrap();
    let mut proposal: Value =
        serde_json::from_slice(&session.scene_states(Some("R1C1"), Some('E')).unwrap()).unwrap();
    proposal["controls"][0]["value"] = json!(true);
    let bytes = serde_json::to_vec(&proposal).unwrap();
    let plan = session.plan_document(&bytes).unwrap();
    let next = session
        .apply_document(&bytes, plan["plan_id"].as_str().unwrap())
        .unwrap();
    let revision = before
        .diff(&RevisionSnapshot::source(next).unwrap())
        .unwrap();
    assert_eq!(
        revision["differences"],
        json!([{"kind":"changed","before":false,"after":true,"path":"/qc/rows/0/cells/0/bypass/scenes/E"}])
    );
    assert_eq!(revision["candidate_contents_match"], false);
    assert_eq!(revision["mapping_match"], true);
    assert!(before.diff(&set_snapshot(&index(), &members())).is_err());
}
