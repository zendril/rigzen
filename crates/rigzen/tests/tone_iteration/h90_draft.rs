use super::*;

// JSON and YAML, CLI and a real offline assistant must make the same
// independent decision about eligibility for a standalone program.
#[test]
fn drafts_do_not_bypass_standalone_program_validation() {
    let work = std::env::temp_dir().join(format!("rigzen-h90-draft-{}", std::process::id()));
    fs::create_dir(&work).unwrap();
    let sample = rigzen_core::h90::tone::EXAMPLE.replace("Example", "Synthetic Reference");
    let source = rigzen_core::source::Source::parse(sample.as_bytes()).unwrap();
    let reference = work.join("reference.pgm90");
    fs::write(
        &reference,
        &source.build().unwrap().files["h90-offline.pgm90"],
    )
    .unwrap();
    let (mut child, mut send) = start_mcp(&work, &["--h90", "--h90-reference", "reference.pgm90"]);
    send(
        "initialize",
        json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}),
    );
    send("notifications/initialized", json!({}));
    let mut call = |name: &str, args: Value| {
        send("tools/call", json!({"name":name,"arguments":args}))["structuredContent"].clone()
    };
    let models = call("h90_models", json!({}));
    assert_eq!(
        models,
        cli(
            &work,
            &["models", "--h90", "--h90-reference", "reference.pgm90"]
        )
    );
    assert_eq!(models["references"]["checked_files"], 1);
    assert_eq!(models["references"]["layouts"][0]["rebuilt_controls"], 10);
    assert!(!models.to_string().contains("Synthetic Reference"));
    fs::remove_file(reference).unwrap();
    assert_eq!(models, call("h90_models", json!({})));
    let doc = models["draft"]["example_yaml"].as_str().unwrap();
    // A loose reference never substitutes for the prechecked library.
    for reviewed in [false, true] {
        assert!(
            call(
                "h90_draft",
                json!({"definition":doc,"native":true,"reviewed":reviewed})
            )
            .get("error")
            .is_some()
        );
    }
    let file = work.join("pair.yaml");
    fs::write(&file, doc).unwrap();
    let assignments = json!([
        {"at":"a.assignments","control":"Mix","value":{"midi_cc":20,"range":[0,1]}},
        {"at":"b.assignments","control":"Tremolo Speed","value":{"expression":[1,0]}}
    ]);
    let draft = call("h90_draft", json!({"definition":doc,"changes":assignments}));
    assert_eq!(
        draft,
        cli(
            &work,
            &[
                "h90-draft",
                "pair.yaml",
                "--changes",
                &assignments.to_string()
            ]
        )
    );
    assert_eq!(draft["native_roundtrip_verified"], true);
    assert_eq!(draft["eligible_for_review"], false);
    assert_eq!(draft["device_access"], false);
    // The offline replacement path accepts this pair independently, yet it
    // cannot authorize the live installer or accept a sparse working patch.
    let source = draft["yaml"].as_str().unwrap();
    fs::write(work.join("complete.yaml"), source).unwrap();
    let accepted = call("h90_resolve", json!({"definition":source}));
    assert_eq!(accepted, cli(&work, &["h90-resolve", "complete.yaml"]));
    assert_eq!(accepted["assignments"], json!([1, 1]));
    let output = cli(
        &work,
        &["h90-resolve", "complete.yaml", "--out", "accepted.yaml"],
    );
    assert!(output.get("yaml").is_none());
    let yaml = fs::read_to_string(work.join("accepted.yaml")).unwrap();
    assert_eq!(accepted["yaml"], yaml);
    fs::remove_file(work.join("complete.yaml")).unwrap();
    let simulation = cli(
        &work,
        &["h90-rehearse", "accepted.yaml", "--receiver", "second"],
    );
    assert_eq!(
        simulation,
        call(
            "h90_rehearse",
            json!({"definition":yaml,"receiver":"second"})
        )
    );
    assert_eq!(simulation["repeat"]["configuration_operations"], 0);
    assert_eq!(simulation["saved_on_device"], false);
    for (name, definition) in [
        ("h90_rehearse", source),
        ("h90_check", &yaml),
        ("h90_resolve", rigzen_core::h90::tone::WORKING),
    ] {
        assert!(
            call(name, json!({"definition":definition}))
                .get("error")
                .is_some()
        );
    }
    assert!(
        !app()
            .current_dir(&work)
            .args(["h90-resolve", "pair.yaml", "--out", "accepted.yaml"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(
        fs::read_to_string(work.join("accepted.yaml")).unwrap(),
        yaml
    );
    let edits = json!([{"at":"A","control":"Size","value":42},
        {"at":"layout","control":"routing","value":"series"}]);
    let revised = call("h90_resolve", json!({"definition":yaml,"changes":edits}));
    assert_eq!(
        revised,
        cli(
            &work,
            &[
                "h90-resolve",
                "accepted.yaml",
                "--changes",
                &edits.to_string()
            ]
        )
    );
    assert_eq!(revised["changed"], true);
    assert_eq!(revised["definition"]["a"]["controls"]["size"], 42.);
    assert_eq!(revised["routing"], "series");
    for side in ["a", "b"] {
        assert_eq!(
            revised["definition"][side]["assignments"],
            accepted["definition"][side]["assignments"]
        );
    }
    assert_eq!(
        call(
            "h90_resolve",
            json!({"definition":revised["yaml"],"changes":edits})
        )["changed"],
        false
    );
    for control in ["Mix", "Unknown"] {
        assert!(
            call(
                "h90_resolve",
                json!({"definition":yaml,"changes":[{"side":"A","control":control,"value":24}]})
            )
            .get("error")
            .is_some()
        );
    }
    // File-only controller changes are checked against the same complete
    // program in both interfaces. A stale batch cannot publish a file.
    let controllers = &accepted["controller_assignments"];
    let mix = &controllers["a.assignments"]["controls"]["Mix"];
    assert_eq!(mix["allowed_cc"], json!([20, 21]));
    let changes = json!([
        {"at":"a.assignments","control":"Mix","value":{
            "expected":mix["current"],"set":{"midi_cc":21,"range":[1,0]}}},
        {"at":"a.assignments","control":"Decay","value":{
            "expected":"unassigned","set":{"hot_switch":2,"end":0.5}}},
        {"at":"b.assignments","control":"Tremolo Speed","value":{
            "expected":controllers["b.assignments"]["controls"]["Tremolo Speed"]["current"],
            "set":"unassigned"}}
    ]);
    let changed = call("h90_resolve", json!({"definition":yaml,"changes":changes}));
    assert_eq!(
        changed,
        cli(
            &work,
            &[
                "h90-resolve",
                "accepted.yaml",
                "--changes",
                &changes.to_string()
            ]
        )
    );
    assert_eq!(changed["assignments"], json!([2, 0]));
    assert_eq!(changed["device_access"], false);
    let result = cli(
        &work,
        &[
            "h90-resolve",
            "accepted.yaml",
            "--changes",
            &changes.to_string(),
            "--out",
            "controllers.yaml",
        ],
    );
    assert_eq!(result["native_sha256"], changed["native_sha256"]);
    let saved = fs::read_to_string(work.join("controllers.yaml")).unwrap();
    assert_eq!(changed["yaml"], saved);
    assert_eq!(
        cli(&work, &["h90-resolve", "controllers.yaml"]),
        call("h90_resolve", json!({"definition":saved}))
    );
    assert_eq!(
        call("h90_resolve", json!({"definition":saved,"changes":changes}))["changed"],
        false
    );
    let mut stale = changes.clone();
    stale[0]["value"]["set"]["range"] = json!([0.25, 0.75]);
    assert!(
        call("h90_resolve", json!({"definition":saved,"changes":stale}))
            .get("error")
            .is_some()
    );
    assert!(
        !app()
            .current_dir(&work)
            .args([
                "h90-resolve",
                "controllers.yaml",
                "--changes",
                &stale.to_string(),
                "--out",
                "conflict.yaml"
            ])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(!work.join("conflict.yaml").exists());
    assert_eq!(
        fs::read_to_string(work.join("accepted.yaml")).unwrap(),
        yaml
    );
    assert_eq!(
        fs::read_to_string(work.join("controllers.yaml")).unwrap(),
        saved
    );
    fs::remove_file(work.join("controllers.yaml")).unwrap();
    fs::remove_file(work.join("accepted.yaml")).unwrap();
    assert!(
        call(
            "h90_draft",
            json!({"definition":draft["yaml"],"reviewed":true})
        )
        .get("error")
        .is_some()
    );
    assert!(
        call("h90_check", json!({"definition":draft["yaml"]}))
            .get("error")
            .is_some()
    );
    let revision = json!([
        {"at":"layout","control":"B","value":"Thru"},
        {"at":"layout","control":"routing","value":"series"},
        {"at":"a.assignments","control":"Diffusion","value":{"expression":[0.12,0.85]}}
    ]);
    let result = call(
        "h90_draft",
        json!({"definition":doc,"changes":revision,"reviewed":true}),
    );
    assert_eq!(
        result,
        cli(
            &work,
            &[
                "h90-draft",
                "pair.yaml",
                "--changes",
                &revision.to_string(),
                "--reviewed"
            ]
        )
    );
    let reviewed = app()
        .current_dir(&work)
        .args([
            "h90-draft",
            "pair.yaml",
            "--changes",
            &revision.to_string(),
            "--reviewed",
            "--yaml",
        ])
        .output()
        .unwrap();
    assert!(reviewed.status.success());
    assert_eq!(
        String::from_utf8(reviewed.stdout).unwrap(),
        result["reviewed_yaml"].as_str().unwrap()
    );
    assert_eq!(
        call("h90_check", json!({"definition":result["reviewed_yaml"]}))["valid"],
        true
    );
    assert_eq!(fs::read_to_string(file).unwrap(), doc);
    assert_eq!(fs::read_dir(&work).unwrap().count(), 1);
    drop(send);
    assert!(child.wait().unwrap().success());
    fs::remove_dir_all(work).unwrap();
}

#[test]
fn display_drafts_match_in_cli_and_mcp_without_device_profiles() {
    let work = std::env::temp_dir().join(format!("rigzen-h90-display-{}", std::process::id()));
    fs::create_dir(&work).unwrap();
    let (mut child, mut send) = start_mcp(&work, &["--h90"]);
    send(
        "initialize",
        json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}),
    );
    send("notifications/initialized", json!({}));
    let mut call = |name: &str, args: Value| {
        send("tools/call", json!({"name":name,"arguments":args}))["structuredContent"].clone()
    };
    let models = call("h90_models", json!({"algorithm":"micropitch"}));
    assert_eq!(
        models,
        cli(&work, &["models", "--h90", "--algorithm", "micropitch"])
    );
    assert_eq!(models["algorithms"], json!({}));
    let extra = &models["draft"]["display"];
    assert_eq!(extra["scope"], "draft_only");
    assert_eq!(extra["algorithms"].as_object().unwrap().len(), 1);
    let fields = &extra["algorithms"]["MicroPitch"]["controls"];
    assert_eq!(fields["Pitch B"]["min"], -50.);
    assert_eq!(fields["Pitch A"]["unit"], "cents");
    assert_eq!(
        fields["Mod Rate"]["requires"],
        json!({"control":"Mod Source","any_of":["LFO"]})
    );
    let input = json!({"format":"rigzen.h90.draft","version":1,"name":"Stereo",
       "a":{"algorithm":"MicroPitch","controls":{"Pitch A":5,"Pitch B":-7}},
       "b":{"algorithm":"UltraTap","controls":{"Taps":24,"Chop":"Triangle"}}})
    .to_string();
    let file = work.join("display.yaml");
    let edits = json!([
        {"at":"A","control":"Mod Source","value":"LFO"},
        {"at":"A","control":"Mod Rate","value":0.8},
        {"at":"B","control":"Taps","value":64},
        {"at":"B","control":"Chop","value":"Off"}
    ]);
    let mut text = input;
    for changed in [true, false] {
        fs::write(&file, &text).unwrap();
        let result = call("h90_draft", json!({"definition":text,"changes":edits}));
        assert_eq!(
            result,
            cli(
                &work,
                &["h90-draft", "display.yaml", "--changes", &edits.to_string()]
            )
        );
        assert_eq!(result["changed"], changed);
        assert_eq!(result["device_write_allowed"], false);
        assert_eq!(result["native_roundtrip_verified"], false);
        assert_eq!(result["eligible_for_review"], false);
        assert_eq!(result["definition"]["a"]["controls"]["Pitch B"], -7.);
        assert_eq!(result["definition"]["b"]["controls"]["Chop"], "Off");
        assert_eq!(result["definition"]["b"]["controls"]["Taps"], 64.);
        if !changed {
            assert_eq!(result["yaml"], text);
        }
        text = result["yaml"].as_str().unwrap().to_owned();
    }
    for bad in [
        json!({"at":"B","control":"Taps","value":2.5}),
        json!({"at":"A","control":"Pitch B","value":1}),
        json!({"at":"A","control":"Mod Source","value":"-Env"}),
        json!({"at":"B","control":"Chop","value":"sine"}),
        json!({"at":"B","control":"Length","value":2}),
        json!({"at":"a.assignments","control":"Pitch A","value":{"expression":[0,1]}}),
    ] {
        let changes = json!([{"at":"A","control":"Pitch A","value":15},bad]);
        let denied = call("h90_draft", json!({"definition":text,"changes":changes}));
        assert!(denied.get("error").is_some() && denied.get("yaml").is_none());
        let denied = app()
            .current_dir(&work)
            .args([
                "h90-draft",
                "display.yaml",
                "--changes",
                &changes.to_string(),
            ])
            .output()
            .unwrap();
        assert!(!denied.status.success() && denied.stdout.is_empty());
    }
    assert!(
        call("h90_draft", json!({"definition":text,"reviewed":true}))
            .get("error")
            .is_some()
    );
    assert_eq!(fs::read_to_string(file).unwrap(), text);
    let pair = json!({"format":"rigzen.h90.draft","version":1,"name":"Step",
        "a":{"algorithm":"SP2016 Reverb","controls":{"Reverb Type":"Room","Low Freq":150}},
        "b":{"algorithm":"Shimmer","controls":{"Pitch Shift A":700}}})
    .to_string();
    fs::write(work.join("modes.yaml"), &pair).unwrap();
    let settings = call("h90_draft", json!({"definition":pair}));
    assert_eq!(settings, cli(&work, &["h90-draft", "modes.yaml"]));
    for change in [
        json!({"at":"A","control":"Low Freq","value":125}),
        json!({"at":"A","control":"Reverb Type","value":"Plate"}),
        json!({"at":"B","control":"Pitch Shift A","value":650}),
    ] {
        let changes = json!([change]);
        assert!(
            call("h90_draft", json!({"definition":pair,"changes":changes}))
                .get("error")
                .is_some()
        );
        assert!(
            !app()
                .current_dir(&work)
                .args(["h90-draft", "modes.yaml", "--changes", &changes.to_string()])
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    drop(send);
    assert!(child.wait().unwrap().success());
    fs::remove_dir_all(work).unwrap();
}

#[test]
fn offline_regression_counts_effects_without_thru_or_device_access() {
    let output = app().arg("h90-regression").output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["algorithms"], report["registered_algorithms"]);
    let profiles = report["drafts"]["display"].as_array().unwrap();
    let names = profiles
        .iter()
        .map(|p| p["algorithm"].as_str().unwrap())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(names.len(), profiles.len());
    assert!(names.len() >= 68);
    for name in ["Hall", "Octaver", "DynaVerb"] {
        assert!(names.contains(name));
    }
    assert!(
        profiles
            .iter()
            .all(|p| p["controls_on_each_side"].as_u64().unwrap() > 0
                && p["unchanged_repeat"] == true)
    );
    assert_eq!(
        report["algorithms"],
        report["drafts"]["algorithms_on_both_sides"]
    );
    assert_eq!(report["device_writes"], 0);
    assert_eq!(report["saved"], false);
    assert_eq!(report["recall_verified"], false);
    let wrong = app()
        .args(["h90-regression", "--expect-algorithms", "0"])
        .output()
        .unwrap();
    assert!(!wrong.status.success());
    assert!(String::from_utf8_lossy(&wrong.stderr).contains("excluding Thru"));
}
