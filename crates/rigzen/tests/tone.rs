//! The same musical requests through a real stdio client and an independent
//! local CLI session. Both are offline and share no state.
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Command, Stdio},
};

#[path = "support/adjustments.rs"]
mod adjustments;
#[path = "tone_iteration/h90_draft.rs"]
mod h90_draft;

fn app() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rigzen"));
    cmd.arg("tone");
    cmd
}
fn cli(dir: &Path, args: &[&str]) -> Value {
    let out = app().current_dir(dir).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn start_mcp(
    work: &Path,
    args: &[&str],
) -> (
    std::process::Child,
    impl FnMut(&str, Value) -> Value + use<>,
) {
    let mut child = app()
        .arg("mcp")
        .args(args)
        .current_dir(work)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut id = 0;
    let send = move |method: &str, params: Value| {
        id += 1;
        let mut msg = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        if method.starts_with("notifications/") {
            msg.as_object_mut().unwrap().remove("id");
        }
        writeln!(stdin, "{msg}").unwrap();
        if msg.get("id").is_none() {
            return Value::Null;
        }
        let response: Value =
            serde_json::from_str(&lines.next().expect("MCP closed").unwrap()).unwrap();
        assert_eq!(response["id"], id);
        assert!(response.get("error").is_none(), "{response}");
        response["result"].clone()
    };
    (child, send)
}

#[test]
fn ai_can_author_and_revise_a_new_tone_without_a_capture_or_device() {
    let work = std::env::temp_dir().join(format!("rigzen-tone-{}", std::process::id()));
    fs::create_dir(&work).unwrap();
    let (mut child, mut send) = start_mcp(&work, &[]);
    let hello = send(
        "initialize",
        json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}),
    );
    assert_eq!(hello["serverInfo"]["name"], "rigzen-tone");
    send("notifications/initialized", json!({}));
    let listing = send("tools/list", json!({}));
    for t in listing["tools"].as_array().unwrap() {
        assert_eq!(t["annotations"]["openWorldHint"], false);
        for key in [
            "capture", "path", "device", "session", "execute", "position", "mic_map",
        ] {
            assert!(t["inputSchema"]["properties"].get(key).is_none());
        }
    }
    let mut call = |name: &str, args: Value| {
        let result = send("tools/call", json!({"name":name,"arguments":args}));
        result["structuredContent"].clone()
    };
    let effects = call("h90_models", json!({"algorithm":"Room"}));
    assert_eq!(
        effects,
        cli(&work, &["models", "--h90", "--algorithm", "Room"])
    );
    assert_eq!(
        effects["program_settings"]["fields"]["tempo_bpm"]["domain"]["max"],
        500.
    );
    assert_eq!(
        effects["effect_settings"]["fields"]["tails"]["working_write"],
        false
    );
    let compact = effects["program_yaml"].as_str().unwrap();
    let built = call("h90_check", json!({"definition":compact}));
    assert_eq!(built["native_roundtrip_verified"], true, "{built}");
    assert_eq!(built["hardware_verified"], false);
    assert_eq!(built["device_access"], false);
    assert_eq!(built["definition"]["a"]["controls"]["Mix"], 24.);
    let bad = call(
        "h90_check",
        json!({"definition":compact.replace("Mix: 24","Mix: 123")}),
    );
    assert!(bad.get("error").is_some());
    let models = call("tone_models", json!({"id":1183}));
    assert_eq!(models, cli(&work, &["models", "1183"]));
    let split = &models["authoring"]["parallel"];
    let mixer = call("tone_models", json!({"id":split["mixer"]["id"]}));
    assert_eq!(mixer, cli(&work, &["models", "11000"]));
    let key = mixer["models"][0]["controls"][2]["key"].as_str().unwrap();
    let branch = json!({"format":"rigzen.tone","version":1,"name":"Paths","parallel":split["example"],
        "blocks":{"R3C2":{"id":1183},"R4C2":{"id":1139}},
        "lanes":{(split["mixer"]["at"].as_str().unwrap()):{(key):-4}}});
    let pending = call("tone_preview", json!({"definition":branch.to_string()}));
    assert_eq!(pending["insertions"], 2, "{pending}");
    assert_eq!(pending["changes"][0]["at"], "R3.mixer");
    assert_eq!(pending["changes"][0]["control"], "LEVEL B (dB)");
    let mut yaml="format: rigzen.tone\nversion: 1\nname: Quiet Lights\nblocks:\n  R1C2: {id: 1183, controls: {GAIN: 2.5, TREBLE: 4}}\n  R1C4: {id: 12081}\n  R1C5: {id: 8012, controls: {\"MIX (%)\": 14}}\n".to_owned();
    let check = call("tone_check", json!({"definition":yaml}));
    assert_eq!(check["valid"], true, "{check}");
    assert!(fs::read_dir(&work).unwrap().next().is_none());
    let source = work.join("sound.yaml");
    fs::write(&source, serde_json::to_vec(&built["definition"]).unwrap()).unwrap();
    let compiled = cli(&work, &["check", "sound.yaml"]);
    assert_eq!(compiled["definition"], built["definition"]);
    let before = fs::read(&source).unwrap();
    let group = json!([
        {"at":"program","control":"mix_percent","value":80},
        {"at":"a.settings","control":"input_gain_db","value":-1.5},
        {"at":"A","control":"Mix","value":33},
        {"at":"a.assignments","control":"Mix","value":{"midi_cc":21,"range":[1,0]}},
        {"at":"a.assignments","control":"Diffusion","value":{"remove":true}}
    ]);
    let revised = call("h90_adjust", json!({"definition":compact,"changes":group}));
    assert_eq!(
        revised,
        cli(
            &work,
            &["adjust", "sound.yaml", "--changes", &group.to_string()]
        )
    );
    assert_eq!(revised["native_roundtrip_verified"], true);
    assert_eq!(revised["program_profile"]["program"]["mix_percent"], 80);
    assert_eq!(revised["program_profile"]["a"]["input_gain_db"], -1.5);
    assert_eq!(revised["definition"]["a"]["controls"]["Mix"], 33.);
    assert_eq!(
        revised["definition"]["a"]["assignments"],
        json!({"Mix":{"midi_cc":21,"range":[1.,0.]}})
    );
    assert_eq!(revised["hardware_verified"], false);
    for invalid in [
        json!({"at":"program","control":"mix_percent","value":2.5}),
        json!({"at":"a.settings","control":"tempo_bpm","value":120}),
        json!({"at":"a.assignments","control":"Mix","value":{"midi_cc":127,"range":[0,1]}}),
        json!({"at":"a.assignments","control":"Diffusion","value":{"remove":true}}),
        json!({"at":"a.settings","side":"A","control":"tails","value":true}),
    ] {
        assert!(
            call(
                "h90_adjust",
                json!({"definition":compact,"changes":[invalid]})
            )
            .get("error")
            .is_some()
        );
    }
    assert!(
        !app()
            .current_dir(&work)
            .args([
                "adjust",
                "sound.yaml",
                "--at",
                "a.assignments",
                "--control",
                "Mix",
                "--value",
                r#"{"midi_cc":20,"midi_cc":21,"range":[1,0]}"#
            ])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(before, fs::read(&source).unwrap());
    let mut pedal = built["yaml"].clone();
    for (field, number) in [("size", 62.), ("Mix", 22.), ("Low Level", 41.)] {
        let next = call(
            "h90_adjust",
            json!({"definition":pedal,"side":"A","control":field,"value":number}),
        );
        assert_eq!(next["native_roundtrip_verified"], true, "{next}");
        assert_eq!(
            next["definition"]["a"]["assignments"],
            built["definition"]["a"]["assignments"]
        );
        if field == "size" {
            let changed = cli(
                &work,
                &[
                    "adjust",
                    "sound.yaml",
                    "--at",
                    "A",
                    "--control",
                    "Size",
                    "--value",
                    "62",
                ],
            );
            assert_eq!(changed, next);
            assert_eq!(before, fs::read(&source).unwrap());
        }
        pedal = next["yaml"].clone();
    }
    let final_doc = call("h90_check", json!({"definition":pedal}));
    for (name, value) in [("Size", 62.), ("Mix", 22.), ("Low Level", 41.)] {
        assert_eq!(final_doc["definition"]["a"]["controls"][name], value);
    }
    for req in [
        json!({"definition":pedal,"side":"B","control":"Mix","value":17}),
        json!({"definition":pedal,"side":"A","control":"Mix","value":-1}),
        json!({"definition":pedal,"side":"A","control":"Mix","value":"25"}),
        json!({"side":"A","control":"Mix","value":27}),
    ] {
        assert!(call("h90_adjust", req).get("error").is_some());
    }
    for bad in [
        vec!["apply", "sound.yaml"],
        vec!["save", "sound.yaml", "--simulate"],
        vec!["preview", "sound.yaml", "--mic-map", "absent"],
    ] {
        assert!(
            !app()
                .current_dir(&work)
                .args(bad)
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    let file = "sound.yaml";
    let apply = ["apply", file, "--simulate", "--session", "work"];
    for (n, (at, key, v)) in [
        ("", "", 0.),
        ("R1C2", "GAIN", 3.5),
        ("R1C2", "TREBLE", 3.25),
        ("R1C5", "MIX (%)", 18.),
        ("R1C4", "LEVEL [10] (dB)", -6.),
    ]
    .into_iter()
    .enumerate()
    {
        let mut preview = if n == 0 {
            call("tone_preview", json!({"definition":yaml}))
        } else {
            call("tone_adjust", json!({"at":at,"control":key,"value":v}))
        };
        assert!(preview.get("error").is_none(), "{preview}");
        if n > 0 {
            let cli_revision = cli(
                &work,
                &[
                    "adjust",
                    file,
                    "--at",
                    at,
                    "--control",
                    key,
                    "--value",
                    &v.to_string(),
                ],
            );
            assert_eq!(cli_revision["yaml"], preview["yaml"]);
        }
        yaml = preview
            .as_object_mut()
            .unwrap()
            .remove("yaml")
            .unwrap()
            .as_str()
            .unwrap()
            .to_owned();
        fs::write(&source, &yaml).unwrap();
        assert_eq!(cli(&work, &["preview", file, "--session", "work"]), preview);
        let active = call("tone_apply", json!({"preview_id":preview["preview_id"]}));
        assert_eq!(cli(&work, &apply), active);
        assert_eq!(active["revision"], n + 1);
        if n > 0 {
            assert_eq!(active["insertions"], 0);
            assert_eq!(active["request_count"], 1);
            assert_eq!(active["changes"][0]["control"], key);
            if at == "R1C4" {
                assert_eq!(active["changes"][0]["mic_preview_required"], true);
            }
        }
        assert!(
            call("tone_apply", json!({"preview_id":preview["preview_id"]}))
                .get("error")
                .is_some()
        );
    }
    // Ask for one new block on this grid, then adjust it using the same
    // session. The CLI never receives a placement script or a second file.
    let mut expanded = cli(&work, &["status", "--session", "work"])["definition"].clone();
    expanded["blocks"]["R1C7"] = json!({"id":16005});
    let mut last = Value::Null;
    for n in 0..2 {
        let mut review = if n == 0 {
            call("tone_preview", json!({"definition":expanded.to_string()}))
        } else {
            call(
                "tone_adjust",
                json!({"at":"R1C7","control":"LEVEL (dB)","value":-3}),
            )
        };
        assert!(review.get("error").is_none(), "{review}");
        yaml = review
            .as_object_mut()
            .unwrap()
            .remove("yaml")
            .unwrap()
            .as_str()
            .unwrap()
            .to_owned();
        fs::write(&source, &yaml).unwrap();
        assert_eq!(review, cli(&work, &["preview", file, "--session", "work"]));
        last = call("tone_apply", json!({"preview_id":review["preview_id"]}));
        assert_eq!(last, cli(&work, &apply));
        assert_eq!(last["insertions"], 1 - n);
        assert_eq!(last["request_count"], 1);
        assert_eq!(last["preset_switches"], 0);
    }
    let unchanged = cli(&work, &apply);
    assert_eq!(unchanged["request_count"], 0);
    assert_eq!(unchanged["revision"], 7);
    assert_eq!(unchanged["device_write_allowed"], false);
    assert_eq!(unchanged["device_access"], false);
    let level = &unchanged["working_mic_levels"][0];
    assert_eq!(level["requires_exact_preview"], true);
    assert_eq!(level["requires_catalog_match"], true);
    assert_eq!(level["hardware_verified"], false);
    assert_eq!(level["persistence_verified"], false);
    assert!(unchanged.get("offline_controls").is_none());
    assert_eq!(call("tone_status", json!({}))["yaml"], yaml);
    assert!(
        call("tone_save", json!({"definition_id":"old"}))
            .get("error")
            .is_some()
    );
    let mut saved = call("tone_save", json!({"definition_id":last["definition_id"]}));
    assert_eq!(saved["simulated_recall_matches"], true);
    assert_eq!(saved["yaml"], yaml);
    saved.as_object_mut().unwrap().remove("yaml");
    assert_eq!(
        saved,
        cli(&work, &["save", file, "--session", "work", "--simulate"])
    );
    assert!(
        !app()
            .current_dir(&work)
            .args(apply)
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(fs::read_to_string(source).unwrap(), yaml);
    drop(send);
    assert!(child.wait().unwrap().success());
    fs::remove_dir_all(work).unwrap();
}

#[test]
fn status_rejects_a_concurrent_or_interrupted_session_even_with_a_claimed_success() {
    let work = std::env::temp_dir().join(format!("rigzen-interrupted-{}", std::process::id()));
    fs::create_dir(&work).unwrap();
    let lock = work.join("session.lock");
    fs::write(&lock, []).unwrap();
    fs::write(
        work.join("tone-start.json"),
        br#"{"position":9,"start_id":"synthetic"}"#,
    )
    .unwrap();
    let revision = work.join("revision-000001");
    fs::create_dir(&revision).unwrap();
    fs::write(
        revision.join("update.json"),
        br#"{"saved":true,"can_apply":true}"#,
    )
    .unwrap();
    let status = || {
        app()
            .args(["status", "--session"])
            .arg(&work)
            .output()
            .unwrap()
    };
    let held = fs::File::open(lock).unwrap();
    held.try_lock().unwrap();
    let busy = status();
    assert!(!busy.status.success());
    assert!(String::from_utf8_lossy(&busy.stderr).contains("another process"));
    drop(held);
    let interrupted = status();
    assert!(!interrupted.status.success());
    let report: Value = serde_json::from_slice(&interrupted.stdout).unwrap();
    assert_eq!(report["format"], "rigzen.tone.interrupted");
    assert_eq!(report["phase"], "revision-000001");
    assert_eq!(report["saved"], Value::Null);
    assert_eq!(report["last_verified"], Value::Null);
    assert_eq!(report["can_apply"], false);
    assert_eq!(report["device_access"], false);
    assert_eq!(fs::read_dir(&revision).unwrap().count(), 1);
    fs::remove_dir_all(work).unwrap();
}

#[test]
fn h90_rehearsal_keeps_one_program_and_rejects_stale_or_incomplete_steps() {
    let work = std::env::temp_dir().join(format!("rigzen-h90-rehearsal-{}", std::process::id()));
    fs::create_dir(&work).unwrap();
    let doc = work.join("sound.yaml");
    let model = cli(&work, &["models", "--h90", "--algorithm", "Room"]);
    fs::write(&doc, model["program_yaml"].as_str().unwrap()).unwrap();
    let run = |task: &str| {
        cli(
            &work,
            &[task, "sound.yaml", "--simulate", "--session", "desk"],
        )
    };
    let target = work.join("desk");
    let (mut child, mut send) = start_mcp(&work, &["--h90", "--simulate"]);
    let hello = send(
        "initialize",
        json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}),
    );
    assert!(
        hello["instructions"]
            .as_str()
            .unwrap()
            .starts_with("Offline H90 simulation")
    );
    send("notifications/initialized", json!({}));
    let mut call = |name: &str, args: Value| {
        send("tools/call", json!({"name":name,"arguments":args}))["structuredContent"].clone()
    };
    let spring = r#"{"format":"rigzen.h90","version":1,"name":"Rehearsal","a":{"algorithm":"Spring","assignments":{"Tremolo Speed":{"expression":[0,1]}}}}"#;
    fs::write(&doc, spring).unwrap();
    let original = cli(&work, &["check", "sound.yaml"]);
    assert_eq!(original["working"]["eligible_for_preview"], json!([]));
    let cli_proposal = cli(&work, &["check", "sound.yaml", "--editable-defaults"]);
    let mut proposed = call(
        "h90_check",
        json!({"definition":spring,"editable_defaults":true}),
    );
    let yaml = proposed.as_object_mut().unwrap().remove("yaml").unwrap();
    assert_eq!(proposed, cli_proposal);
    assert_eq!(
        proposed["editable_defaults"]["changes"]
            .as_array()
            .unwrap()
            .len(),
        7
    );
    assert_eq!(
        proposed["working"]["eligible_for_preview"]
            .as_array()
            .unwrap()
            .len(),
        7
    );
    assert_eq!(
        proposed["definition"]["a"]["controls"]["Tremolo Intensity"],
        1.
    );
    assert_eq!(
        original["definition"]["a"]["controls"]["Tremolo Intensity"],
        0.
    );
    assert_eq!(fs::read_to_string(&doc).unwrap(), spring);
    let yaml_out = app()
        .current_dir(&work)
        .args(["check", "sound.yaml", "--editable-defaults", "--yaml"])
        .output()
        .unwrap();
    assert!(yaml_out.status.success());
    assert_eq!(
        String::from_utf8(yaml_out.stdout).unwrap(),
        yaml.as_str().unwrap()
    );
    fs::write(&doc, model["program_yaml"].as_str().unwrap()).unwrap();
    let initial = run("preview");
    assert_eq!(
        call("h90_preview", json!({"definition":model["program_yaml"]})),
        initial
    );
    let prepared = call("h90_apply", json!({"preview_id":initial["preview_id"]}));
    assert_eq!(prepared["device_access"], false);
    assert_eq!(prepared["revision"], 1);
    assert!(
        call("h90_apply", json!({"preview_id":initial["preview_id"]}))
            .get("error")
            .is_some()
    );
    assert_eq!(initial["prepares_program"], true);
    assert!(!target.exists());
    assert_eq!(run("apply"), prepared);
    let sparse = model["working_yaml"].as_str().unwrap();
    fs::write(&doc, sparse.replace("Mix: 24", "Size: 41, Mix: 26")).unwrap();
    let next = run("preview");
    let request = fs::read_to_string(&doc).unwrap();
    assert_eq!(call("h90_preview", json!({"definition":request})), next);
    assert_eq!(next["working_edits"], 2);
    assert_eq!(next["device_writes"], 0);
    let stale = app()
        .current_dir(&work)
        .args([
            "apply",
            "sound.yaml",
            "--simulate",
            "--session",
            "desk",
            "--approve",
            initial["preview_id"].as_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!stale.status.success());
    let changed = call("h90_apply", json!({"preview_id":next["preview_id"]}));
    assert_eq!(changed, run("apply"));
    assert_eq!(changed["revision"], 2);
    let log = target.join("h90-rehearsal.jsonl");
    let baseline = fs::read(&log).unwrap();
    let same = call(
        "h90_adjust",
        json!({"side":"A","control":"Size","value":41}),
    );
    assert_eq!(same["working_edits"], 0);
    assert_eq!(
        call("h90_apply", json!({"preview_id":same["preview_id"]})),
        run("apply")
    );
    assert_eq!(baseline, fs::read(&log).unwrap());
    fs::write(&doc, sparse.replace("Mix: 24", "Mix: 27, Decay: 2")).unwrap();
    let superseded = call("h90_adjust", json!({"side":"A","control":"Mix","value":27}));
    assert_eq!(superseded["working_edits"], 1);
    let blocked = call(
        "h90_preview",
        json!({"definition":fs::read_to_string(&doc).unwrap()}),
    );
    assert_eq!(blocked, run("preview"));
    assert_eq!(blocked["can_apply"], false);
    assert!(
        call("h90_apply", json!({"preview_id":superseded["preview_id"]}))
            .get("error")
            .is_some()
    );
    assert!(
        !app()
            .current_dir(&work)
            .args(["apply", "sound.yaml", "--simulate", "--session", "desk"])
            .output()
            .unwrap()
            .status
            .success()
    );
    let report = cli(&work, &["status", "--session", "desk"]);
    assert_eq!(report["definition"]["a"]["controls"]["Size"], 41.);
    assert_eq!(report["definition"]["a"]["controls"]["Mix"], 26.);
    assert_eq!(report["definition"]["a"]["controls"]["Decay"], 1.5);
    assert_eq!(report["simulated_save"], false);
    assert_eq!(call("h90_status", json!({})), report);
    assert!(
        call(
            "h90_save",
            json!({"definition_id":initial["definition_id"]})
        )
        .get("error")
        .is_some()
    );
    fs::write(&doc, report["yaml"].as_str().unwrap()).unwrap();
    let save = run("save");
    assert_eq!(save["simulated_save"], true);
    assert_eq!(save["hardware_verified"], false);
    assert_eq!(save["recall_verified"], false);
    assert_eq!(
        call("h90_save", json!({"definition_id":report["definition_id"]})),
        save
    );
    assert!(
        call("h90_preview", json!({"definition":model["program_yaml"]}))
            .get("error")
            .is_some()
    );
    drop(send);
    assert!(child.wait().unwrap().success());
    assert_eq!(cli(&work, &["status", "--session", "desk"]), save);
    let mut broken = fs::read(&log).unwrap();
    broken.pop();
    fs::write(log, broken).unwrap();
    assert!(
        !app()
            .current_dir(&work)
            .args(["status", "--session", "desk"])
            .output()
            .unwrap()
            .status
            .success()
    );
    fs::remove_dir_all(&work).unwrap();
}

#[test]
fn h90_status_never_accepts_a_receipt_or_retries_an_incomplete_save() {
    let dir = std::env::temp_dir().join(format!("rigzen-h90-status-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("session.lock"), []).unwrap();
    fs::write(
        dir.join("h90-save.json"),
        br#"{"slot":1,"save_id":"untrusted"}"#,
    )
    .unwrap();
    let out = dir.join("delivery");
    fs::create_dir(&out).unwrap();
    let fake = br#"{"saved_readback_verified":true,"saved":true}"#;
    fs::write(out.join("result.json"), fake).unwrap();
    let status = || {
        app()
            .args(["status", "--session"])
            .arg(&dir)
            .output()
            .unwrap()
    };
    for step in ["save", "working", "active_save"] {
        let result = status();
        assert!(!result.status.success());
        let report: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(report["format"], "rigzen.tone.interrupted");
        assert_eq!(report["mode"], "h90");
        assert_eq!(report["phase"], step);
        assert_eq!(report["automatic_retry"], false);
        assert_eq!(report["can_apply"], false);
        assert_eq!(report["device_access"], false);
        assert!(report["saved"].is_null());
        if step == "save" {
            assert_eq!(fs::read_dir(&out).unwrap().count(), 1);
            assert_eq!(fs::read(out.join("result.json")).unwrap(), fake);
            fs::remove_dir_all(&out).unwrap();
            fs::remove_file(dir.join("h90-save.json")).unwrap();
            fs::write(dir.join("h90-start.json"), fake).unwrap();
        } else if step == "working" {
            fs::write(dir.join("active-save.attempt.json"), fake).unwrap();
        }
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn state_changing_commands_require_a_mode_and_reject_mixed_authority() {
    for args in [
        &[
            "apply",
            "missing.yaml",
            "--simulate",
            "--device",
            "--session",
            "x",
        ][..],
        &[
            "apply",
            "missing.yaml",
            "--muted",
            "--simulate",
            "--session",
            "x",
        ],
        &["mcp", "--device"],
        &["mcp", "--simulate"],
        &["mcp", "--h90", "--simulate", "--capture", "example"],
        &["mcp", "--h90", "--simulate", "--catalog", "example"],
        &[
            "mcp",
            "--h90",
            "--simulate",
            "--session",
            "example",
            "--muted",
            "--device",
            "--approve",
            "example",
        ],
        &["mcp", "--allow-inserts"],
        &["mcp", "--allow-structure"],
        &[
            "mcp",
            "--allow-structure",
            "--session",
            "x",
            "--device",
            "--muted",
            "--approve",
            "x",
        ],
        &[
            "mcp",
            "--h90",
            "--device",
            "--muted",
            "--session",
            "x",
            "--approve",
            "x",
            "--allow-inserts",
        ],
        &["mcp", "--session", "x"],
        &["mcp", "--device", "--session", "x", "--muted"],
        &["mcp", "--device", "--session", "x", "--approve", "x"],
        &[
            "mcp",
            "--device",
            "--session",
            "x",
            "--muted",
            "--approve",
            "x",
            "--capture",
            "x",
        ],
        &["preview", "missing.yaml", "--position", "0"],
        &["save", "missing.yaml", "--device"],
        &[
            "save",
            "missing.yaml",
            "--confirm-active",
            "37",
            "--session",
            "x",
        ],
        &[
            "save",
            "missing.yaml",
            "--device",
            "--muted",
            "--approve",
            "x",
            "--session",
            "x",
            "--confirm-active",
            "1",
        ],
        &[
            "save",
            "missing.yaml",
            "--device",
            "--muted",
            "--approve",
            "x",
            "--session",
            "x",
            "--confirm-active",
            "37",
            "--h90-slot",
            "37",
        ],
        &["mcp", "--h90", "--confirm-active", "37"],
    ] {
        let out = app().args(args).output().unwrap();
        assert_eq!(
            out.status.code(),
            Some(2),
            "{args:?} {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
