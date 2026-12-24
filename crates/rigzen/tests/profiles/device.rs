use super::*;
use rigzen_core::device_profile::{DeviceProfile, embedded};

fn put(f: &Fixture, name: &str, p: &DeviceProfile) {
    fs::write(f.0.join(name), serde_json::to_vec(p).unwrap()).unwrap();
}

#[test]
fn both_device_registries_are_selected_at_startup() {
    let f = Fixture::empty();
    let mut qc = embedded("qc").unwrap();
    qc.sections.get_mut("models").unwrap()["models"][0]["name"] = json!("Synthetic Drive");
    qc.sections.get_mut("models").unwrap()["layouts"][0]["controls"][0]["domain"]["max"] = json!(9);
    let mut h = embedded("h90").unwrap();
    h.sections.get_mut("models").unwrap()["algorithms"][0]["initial"]["mmix"] = json!(31.125);
    put(&f, "q.json", &qc);
    put(&f, "h.json", &h);
    let flags = ["--device-profile", "q.json", "--device-profile", "h.json"];
    let run = |args: &[&str]| f.json(&[&flags[..], args].concat());
    let p = run(&["profiles", "status"]);
    assert_eq!(p["profiles"][0]["sha256"], qc.sha256());
    assert_eq!(p["profiles"][1]["sha256"], h.sha256());
    assert!(
        run(&["tone", "models", "8"])
            .to_string()
            .contains("Synthetic Drive")
    );
    assert!(
        run(&["models", "--h90", "Room"])
            .to_string()
            .contains("31.125")
    );
    assert!(!f.ok(&["tone", "models", "8"]).contains("Synthetic Drive"));
    f.fail(
        &[
            "--device-profile",
            "q.json",
            "--device-profile",
            "q.json",
            "profiles",
            "status",
        ],
        "duplicate device",
    );
    // Inventory never opens a device and must not grant unreviewed tables historical evidence.
    f.fail(&["--device-profile", "q.json", "inventory"], "offline only");
    let receipt = run(&["profiles", "export", "qc", "--active", "--out", "new.json"]);
    assert_eq!(receipt["profile_sha256"], qc.sha256());
    assert_eq!(
        receipt["file_sha256"],
        digest(&fs::read(f.0.join("new.json")).unwrap())
    );
    f.fail(
        &["profiles", "export", "qc", "--out", "new.json"],
        "without overwriting",
    );
    f.ok(&["profiles", "validate", "new.json", "--out", "summary.json"]);
    assert_eq!(get(&f.0.join("summary.json"))["sha256"], qc.sha256());
    f.fail(
        &["--device-profile", "summary.json", "profiles", "status"],
        "invalid device profile",
    );
    let config = run(&["mcp-config", "--demo"]);
    let paths = &config["mcpServers"]["rigzen"]["args"];
    assert_eq!(paths[0], "--device-profile");
    assert!(Path::new(paths[1].as_str().unwrap()).is_absolute());
}

#[test]
fn qualification_requests_and_reports_never_authorize_by_themselves() {
    let f = Fixture::empty();
    let mut qc = embedded("qc").unwrap();
    qc.revision += 1;
    qc.sections.get_mut("models").unwrap()["models"][0]["direct_trials"] =
        json!([{"index":0,"scene":false}]);
    put(&f, "pending.json", &qc);
    let args = ["--device-profile", "pending.json"];
    let status = f.json(&[&args[..], &["profiles", "status"]].concat());
    assert_eq!(status["profiles"][0]["requires_offline"], true);
    f.fail(&[&args[..], &["inventory"]].concat(), "offline only");
    fs::write(
        f.0.join("report.json"),
        r#"{"format":"rigzen.profile-qualification","qualified":true}"#,
    )
    .unwrap();
    f.fail(
        &[
            &args[..],
            &["profiles", "qualify", "qc", "--manifest", "report.json"],
        ]
        .concat(),
        "unknown field",
    );
    f.fail(
        &[
            &args[..],
            &[
                "--qualify-with",
                "report.json",
                "--qualification-sha256",
                "invented",
                "inventory",
            ],
        ]
        .concat(),
        "unknown field",
    );
    f.fail(
        &[&args[..], &["--qualify-with", "report.json", "inventory"]].concat(),
        "--qualification-sha256",
    );
}

#[test]
fn assistant_keeps_the_validated_snapshot_without_path_or_write_tools() {
    let f = Fixture::empty();
    f.ok(&["profiles", "export", "qc", "--out", "q.json"]);
    let flags = ["--device-profile", "q.json", "profiles", "status"];
    check_profile_server(&f, &flags, "q.json");
    f.fail(&flags, "invalid device profile");
}

fn check_profile_server(f: &Fixture, flags: &[&str], mutate: &str) {
    let expected = f.json(flags);
    let inventory = flags.contains(&"inventory");
    let page = inventory
        .then(|| f.json(&[flags, &["--stage", "replacement", "--state", "unverified"]].concat()));
    let mut child = f
        .command(flags)
        .arg("--mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut send = |msg: Value| {
        writeln!(input, "{msg}").unwrap();
        if msg.get("id").is_none() {
            return Value::Null;
        }
        let answer: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
        assert_eq!(answer["id"], msg["id"]);
        answer["result"].clone()
    };
    send(
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}),
    );
    send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
    fs::write(f.0.join(mutate), b"invalid after startup").unwrap();
    let list = send(json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}));
    assert_eq!(list["tools"].as_array().unwrap().len(), 2);
    let tools = if let Some(page) = page {
        let query = send(
            json!({"jsonrpc":"2.0","id":30,"method":"tools/call","params":{"name":"inventory_query","arguments":{"stage":"replacement","state":"unverified"}}}),
        );
        assert_eq!(query["structuredContent"], page);
        assert_eq!(page["matches"], 1);
        vec!["inventory_summary"]
    } else if flags.contains(&"status") {
        vec!["profile_status", "profile_report"]
    } else {
        vec!["profile_report"]
    };
    for (i, name) in tools.iter().enumerate() {
        let call = |id: usize, args: Value| json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":args}});
        assert_eq!(
            send(call(3 + 2 * i, json!({})))["structuredContent"],
            expected
        );
        assert_eq!(
            send(call(4 + 2 * i, json!({"path":"any"})))["isError"],
            true
        );
    }
    drop(input);
    assert!(child.wait().unwrap().success());
}

#[test]
fn deployment_inventory_shares_a_read_only_snapshot_and_preserves_independent_stages() {
    let f = Fixture::empty();
    f.ok(&["source", "example", "--out", "sample"]);
    let layout = "format: rigzen.deployment\nversion: 1\ndevices:\n  h90: {family: h90}\nprograms:\n  room: {source: sample/first.json, slot: 1}\n";
    fs::write(f.0.join("rig.yaml"), layout).unwrap();
    let args = ["inventory", "--deployment", "rig.yaml"];
    let summary = f.json(&args);
    assert_eq!(summary["deployment"]["simulated_deployment_ready"], true);
    assert_eq!(summary["device_writes"], 0);
    assert_eq!(summary["totals"]["managed_sound"]["reopen"]["supported"], 1);
    let html = [&args[..], &["--html", "private.html"]].concat();
    f.ok(&html);
    let page = fs::read_to_string(f.0.join("private.html")).unwrap();
    assert!(page.contains("Managed sounds") && page.contains("simulated_deployment_ready"));
    f.fail(
        &[&args[..], &["--stage", "hardware_passed"]].concat(),
        "unknown stage",
    );
    check_profile_server(&f, &args, "rig.yaml");
    assert!(
        f.command(&args)
            .output()
            .unwrap()
            .status
            .code()
            .is_some_and(|c| c != 0)
    );
}

#[test]
fn acceptance_is_a_fixed_offline_report_with_separate_verified_audio_inputs() {
    let f = Fixture::empty();
    fs::write(f.0.join("room.yaml"), rigzen_core::h90::tone::EXAMPLE).unwrap();
    let layout = "format: rigzen.deployment\nversion: 1\ndevices:\n  h90: {family: h90}\nprograms:\n  room: {source: room.yaml, slot: 12}\n";
    fs::write(f.0.join("rig.yaml"), layout).unwrap();
    let args = ["profiles", "acceptance", "rig.yaml"];
    let r = f.json(&args);
    assert_eq!(r["format"], "rigzen.recovery-acceptance");
    assert_eq!(r["scenarios"]["empty_rig"]["simulated_saves"], 1);
    assert!(r["scenarios"]["replace"].get("qc").is_none());
    assert_eq!(r["device_access"], false);
    assert_eq!(r["execution_allowed"], false);
    assert_eq!(r["audio_verified"], false);
    f.fail(
        &[&args[..], &["--sound", "room"]].concat(),
        "unexpected argument",
    );
    f.fail(
        &[&args[..], &["--out", "rig.yaml"]].concat(),
        "without overwriting",
    );
    f.ok(&[&args[..], &["--out", "acceptance.json"]].concat());
    assert_eq!(get(&f.0.join("acceptance.json")), r);
    f.ok(&["audio", "demo", "--out", "levels"]);
    let with_audio = [&args[..], &["--audio-session", "levels"]].concat();
    let measured = f.json(&with_audio);
    assert_eq!(measured["scenarios"], r["scenarios"]);
    assert_eq!(measured["audio_verified"], false);
    let music = &measured["musical_checks"];
    assert_eq!(music["linked_to_restored_device"], false);
    let result = &music["measurements"];
    assert_eq!(result["comparison"]["origin"], "synthetic");
    let headroom = |i: usize| {
        result["headroom"][i]["headroom_to_ceiling_db"]
            .as_f64()
            .unwrap()
    };
    assert!((headroom(2) - headroom(0) - 6.02).abs() < 0.01);
    let pass = f.0.join("levels/pass-02.wav");
    let mut bytes = fs::read(&pass).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(pass, bytes).unwrap();
    f.fail(&with_audio, "checksum mismatch");
    check_profile_server(&f, &args, "rig.yaml");
}

#[test]
fn configuration_coverage_is_scoped_read_only_and_identical_in_cli_plan_and_mcp() {
    let f = Fixture::empty();
    let base = f.json(&["profiles", "coverage"]);
    assert_eq!(base["format"], "rigzen.configuration-capabilities");
    assert_eq!(base["classifications"].as_object().unwrap().len(), 5);
    assert_eq!(
        base["devices"]["qc"]["global_io"]["classification"],
        "requires_manual_provisioning"
    );
    let pedal = f.json(&["profiles", "coverage", "--device", "h90"]);
    assert!(pedal["devices"].get("qc").is_none());
    f.fail(
        &["profiles", "coverage", "--simulate-empty"],
        "supply a deployment layout",
    );
    fs::write(f.0.join("room.yaml"), rigzen_core::h90::tone::EXAMPLE).unwrap();
    let layout = "format: rigzen.deployment\nversion: 1\ndevices:\n  h90:\n    family: h90\n    channel: 6\n    requirements:\n      global_midi: {input: DIN}\nprograms:\n  room: {source: room.yaml, slot: 12}\n";
    fs::write(f.0.join("layout.yaml"), layout).unwrap();
    let args = [
        "profiles",
        "coverage",
        "layout.yaml",
        "--device",
        "h90",
        "--simulate-empty",
    ];
    let actual = f.json(&args);
    let plan = f.json(&[
        "profiles",
        "deployment",
        "layout.yaml",
        "--device",
        "h90",
        "--simulate-empty",
    ]);
    assert_eq!(actual, plan["configuration_coverage"]);
    assert_eq!(
        actual["devices"]["h90"]["requirements"][0]["expected"],
        "DIN"
    );
    assert_eq!(
        actual["devices"]["h90"]["requirements"][0]["verified"],
        false
    );
    assert_eq!(actual["full_device_restore_complete"], false);
    assert_eq!(actual["device_writes"], 0);
    f.ok(&[&args[..], &["--out", "result.json"]].concat());
    assert_eq!(get(&f.0.join("result.json")), actual);
    f.fail(
        &[&args[..], &["--out", "layout.yaml"]].concat(),
        "without overwriting",
    );
    assert_eq!(fs::read_to_string(f.0.join("layout.yaml")).unwrap(), layout);
    check_profile_server(&f, &args, "layout.yaml");
}

#[test]
fn restore_reopens_simulated_saves_across_processes_and_shares_read_only_mcp() {
    let f = Fixture::empty();
    f.ok(&["source", "example", "--out", "sample"]);
    let layout = json!({
        "format":"rigzen.deployment","version":1,
        "devices":{"qc":{"family":"quad-cortex"},"h90":{"family":"h90","channel":6}},
        "programs":{"room":{"source":"sample/first.json","slot":1},"manual":{"source":"sample/second.json","slot":12}},
        "presets":{"clean":{"source":"sample/qc.json","setlist":"Live","position":8,
            "on_load":{"h90":"room"},"scenes":{"F":{"h90":"manual","selection":"manual"}}}}
    });
    save(&f.0.join("rig.json"), layout);
    let args = &[
        "profiles",
        "restore",
        "rig.json",
        "--journal",
        "run",
        "--qc-sim",
        "qc",
        "--h90-sim",
        "h90",
    ][..];
    f.fail(
        &[args, &["--start", "--mcp"]].concat(),
        "cannot be used with",
    );
    f.fail(
        &[args, &["--resume", "--mcp"]].concat(),
        "cannot be used with",
    );
    assert!(!f.0.join("run").exists());
    let pause = f.json(
        &[
            args,
            &["--start", "--at", "room", "--stop-after", "after-save"],
        ]
        .concat(),
    );
    assert_eq!(pause["simulated_saves_this_run"], 2);
    assert_eq!(pause["simulation_complete"], false);
    let pedal = f.0.join("h90/01.h90");
    let saved = fs::read(&pedal).unwrap();
    assert_eq!(f.json(args)["simulated_saves_this_run"], 0);
    let result = f.json(&[args, &["--resume"]].concat());
    assert_eq!(result["simulated_saves_this_run"], 1);
    assert_eq!(result["reconciled"], json!(["sound/room"]));
    assert_eq!(
        result["configuration_coverage"]["sound_outcomes"]["simulated_complete"],
        3
    );
    assert_eq!(
        result["configuration_coverage"]["full_device_restore_complete"],
        false
    );
    assert_eq!(result["simulation_complete"], true);
    assert_eq!(result["saved_on_device"], false);
    assert_eq!(fs::read(&pedal).unwrap(), saved);
    f.fail(&[args, &["--start"]].concat(), "new journal");
    let audit = [args, &["--audit"]].concat();
    assert_eq!(f.json(&audit)["full_replay"], true);
    let mut replacement = args.to_vec();
    replacement[4] = "second-run";
    replacement[6] = "second-qc";
    replacement.push("--start");
    assert_eq!(f.json(&replacement)["simulated_saves_this_run"], 1);
    f.ok(&["source", "example", "--verify", "sample"]);
    check_profile_server(&f, &audit, "rig.json");
}

#[test]
fn restore_excludes_other_writers_and_never_repairs_a_missing_or_modified_save() {
    let f = Fixture::empty();
    fs::write(f.0.join("room.yaml"), rigzen_core::h90::tone::EXAMPLE).unwrap();
    save(
        &f.0.join("rig.json"),
        json!({"format":"rigzen.deployment","version":1,
        "devices":{"h90":{"family":"h90"}},"programs":{"room":{"source":"room.yaml","slot":12}}}),
    );
    let args = &[
        "profiles",
        "restore",
        "rig.json",
        "--journal",
        "run",
        "--h90-sim",
        "pedal",
    ][..];
    let resume = [args, &["--resume"]].concat();
    let result = f.json(&[args, &["--start"]].concat());
    assert_eq!(result["simulation_complete"], true);
    let lock = fs::File::open(f.0.join("pedal/simulation.lock")).unwrap();
    lock.try_lock().unwrap();
    f.fail(&resume, "busy");
    drop(lock);
    let slot = f.0.join("pedal/12.h90");
    fs::write(&slot, b"corrupt").unwrap();
    let changed = f.json(&resume);
    assert_eq!(changed["issues"]["sound/room"], "conflict");
    assert_eq!(fs::read(&slot).unwrap(), b"corrupt");
    fs::remove_file(&slot).unwrap();
    assert_eq!(f.json(&resume)["recovery_required"], true);
    assert!(!slot.exists());
    let checkpoint = f.0.join("run/checkpoint.json");
    fs::write(&checkpoint, b"{}").unwrap();
    f.fail(&resume, "invalid recovery record");
    assert!(!slot.exists());
}

#[test]
fn deployment_reviews_a_fixed_private_layout_over_cli_and_mcp() {
    let f = Fixture::empty();
    fs::create_dir(f.0.join("sounds")).unwrap();
    let original = rigzen_core::h90::tone::EXAMPLE;
    fs::write(f.0.join("sounds/room.yaml"), original).unwrap();
    fs::write(f.0.join("rig.yaml"),"format: rigzen.deployment\nversion: 1\ndevices:\n  h90: {family: h90}\nprograms:\n  room: {source: sounds/room.yaml, slot: 12}\n").unwrap();
    let flags = [
        "profiles",
        "deployment",
        "rig.yaml",
        "--simulate-empty",
        "--sound",
        "room",
    ];
    for extra in [
        ["--qc-history", "evidence"],
        ["--qc-source", "collection"],
        ["--qc-preset", "pair"],
    ] {
        f.fail(&[&flags[..3], &extra].concat(), "required arguments");
    }
    let report = f.json(&flags);
    assert_eq!(report["format"], "rigzen.deployment-plan");
    assert_eq!(report["summary"]["proposed_creates"], 1);
    assert_eq!(report["device_write_allowed"], false);
    assert_eq!(
        report["placement_projection"]["repeat_configuration_changes"],
        0
    );
    assert_eq!(f.json(&flags[..3])["summary"]["proposed_creates"], 0);
    f.ok(&[&flags[..], &["--out", "review.json"]].concat());
    assert_eq!(get(&f.0.join("review.json")), report);
    f.fail(
        &[&flags[..], &["--out", "rig.yaml"]].concat(),
        "without overwriting",
    );
    for extra in [
        ["--device", "h90"],
        ["--simulation", "other.yaml"],
        ["--qc-capture", "qc"],
        ["--h90-capture", "h90"],
    ] {
        f.fail(&[&flags[..], &extra].concat(), "cannot be used with");
    }
    check_profile_server(&f, &flags, "rig.yaml");
    assert_eq!(
        fs::read_to_string(f.0.join("sounds/room.yaml")).unwrap(),
        original
    );
}

#[test]
fn deployment_scope_avoids_other_definitions_and_rejects_unsafe_member_paths() {
    let f = Fixture::empty();
    fs::write(f.0.join("room.yaml"), rigzen_core::h90::tone::EXAMPLE).unwrap();
    let mut layout = json!({"format":"rigzen.deployment","version":1,
        "devices":{"qc":{"family":"quad-cortex"},"h90":{"family":"h90"}},
        "programs":{"room":{"source":"room.yaml","slot":1}},
        "presets":{"clean":{"setlist":"Live","position":0,"source":"missing.yaml","on_load":{"h90":"room"}}}});
    let file = f.0.join("rig.json");
    save(&file, layout.clone());
    let args = ["profiles", "deployment", "rig.json", "--device", "h90"];
    f.fail(&args[..3], "missing deployment member");
    assert_eq!(f.json(&args)["summary"]["selected"], 1);
    layout["programs"]["room"]["source"] = json!("../room.yaml");
    save(&file, layout.clone());
    f.fail(&args, "portable adjacent source filename");
    layout["programs"]["room"]["source"] = json!("Room.yaml");
    save(&file, layout);
    f.fail(&args, "missing deployment member");
    #[cfg(unix)]
    {
        let other = Fixture::empty();
        fs::write(other.0.join("room.yaml"), rigzen_core::h90::tone::EXAMPLE).unwrap();
        std::os::unix::fs::symlink(&other.0, f.0.join("sub")).unwrap();
        let mut layout = get(&file);
        layout["programs"]["room"]["source"] = json!("sub/room.yaml");
        save(&file, layout);
        f.fail(&args, "private directory without links");
    }
}

#[test]
fn recovery_review_is_fixed_across_cli_and_mcp_and_preserves_inputs() {
    let f = Fixture::empty();
    let original = rigzen_core::h90::tone::EXAMPLE;
    fs::write(f.0.join("sound.yaml"), original).unwrap();
    let mut profile = embedded("h90").unwrap();
    profile.sections.get_mut("models").unwrap()["algorithms"][0]["initial"]["size"] = json!(75);
    put(&f, "next.json", &profile);
    let args = [
        "profiles",
        "recovery",
        "sound.yaml",
        "--h90-target",
        "next.json",
    ];
    let report = f.json(&args);
    assert_eq!(
        report["manifest"]["devices"]["h90"]["target"]["sha256"],
        profile.sha256()
    );
    assert_eq!(report["proposal"]["review_required"], true);
    assert_eq!(report["device_write_allowed"], false);
    f.ok(&[&args[..], &["--out", "plan.json"]].concat());
    assert_eq!(get(&f.0.join("plan.json")), report);
    f.fail(
        &[&args[..], &["--out", "sound.yaml"]].concat(),
        "without overwriting",
    );
    check_profile_server(&f, &args, "next.json");
    assert_eq!(
        fs::read_to_string(f.0.join("sound.yaml")).unwrap(),
        original
    );
}

#[test]
fn recovery_collection_validates_adjacent_members_and_confines_private_assets() {
    let f = Fixture::empty();
    let collection = rigzen_core::source::example().unwrap();
    for (file, content) in collection.files {
        fs::write(f.0.join(file), content).unwrap();
    }
    let args = [
        "profiles",
        "recovery",
        "collection.json",
        "--collection",
        "--assets",
        "assets.json",
    ];
    fs::create_dir(f.0.join("ir")).unwrap();
    fs::write(f.0.join("ir/file.bin"), b"synthetic").unwrap();
    let mut doc = json!({"format":"rigzen.assets","version":1,
        "assets":[{"kind":"ir","name":"A","file":"ir/file.bin","sha256":digest(b"synthetic")}]});
    save(&f.0.join("assets.json"), doc.clone());
    let report = f.json(&args);
    assert_eq!(report["manifest"]["members"].as_object().unwrap().len(), 3);
    assert_eq!(report["manifest"]["collection"]["candidate_count"], 3);
    doc["assets"][0]["file"] = json!("ir/../collection.json");
    save(&f.0.join("assets.json"), doc);
    f.fail(&args, "portable file");
}

#[test]
fn migration_never_writes_without_approval_and_rejects_stale_input() {
    let f = Fixture::empty();
    let mut q = embedded("qc").unwrap();
    put(&f, "old.json", &q);
    q.revision += 1;
    put(&f, "new.json", &q);
    let tone = "format: rigzen.tone\nversion: 1\nname: Demo\nblocks: {R1C1: {id: 16005, controls: {\"LEVEL (dB)\": 3}}}\n";
    fs::write(f.0.join("in.yaml"), tone).unwrap();
    let flags = [
        "profiles", "migrate", "--from", "old.json", "--to", "new.json", "--tone", "in.yaml",
    ];
    let preview = f.json(&flags);
    assert_eq!(preview["device_writes"], 0);
    assert_eq!(preview["to_sha256"], q.sha256());
    let write = [
        &flags[..],
        &[
            "--write-yaml",
            "out.yaml",
            "--approve",
            preview["review_sha256"].as_str().unwrap(),
        ],
    ]
    .concat();
    assert!(!f.0.join("out.yaml").exists());
    f.ok(&write);
    assert_eq!(
        fs::read_to_string(f.0.join("out.yaml")).unwrap(),
        preview["yaml"]
    );
    f.fail(&write, "without overwriting");
    assert_eq!(fs::read_to_string(f.0.join("in.yaml")).unwrap(), tone);
    fs::write(f.0.join("in.yaml"), tone.replace("Demo", "Change")).unwrap();
    f.fail(&write, "approval mismatch");
}

#[test]
fn verified_update_restart_and_rollback_are_independent_for_each_device() {
    let f = Fixture::empty();
    let mut q = embedded("qc").unwrap();
    let h = embedded("h90").unwrap();
    put(&f, "first", &q);
    put(&f, "other", &h);
    let install = |file: &str, p: &DeviceProfile| {
        f.json(&[
            "profiles",
            "install",
            file,
            "--store",
            "data",
            "--expect-sha256",
            &p.sha256(),
        ])
    };
    let load = || f.json(&["--profile-dir", "data", "profiles", "status"]);
    let previous = q.sha256();
    install("first", &q);
    install("other", &h);
    assert_eq!(load()["profiles"][0]["sha256"], previous);
    q.revision += 1;
    q.sections.get_mut("models").unwrap()["models"][0]["name"] = json!("Synthetic Drive");
    let labels = &mut q.sections.get_mut("models").unwrap()["models"];
    labels
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|m| m["id"] == 16005)
        .unwrap()["name"] = json!("Synthetic Gain");
    put(&f, "new", &q);
    let result = install("new", &q);
    assert_eq!(result["status"], "installed");
    assert!(
        f.ok(&["--profile-dir", "data", "tone", "example"])
            .contains("Synthetic Gain")
    );
    assert_eq!(result["previous_sha256"], previous);
    assert_eq!(load()["profiles"][0]["sha256"], q.sha256());
    assert!(
        f.ok(&["--profile-dir", "data", "tone", "models", "8"])
            .contains("Synthetic Drive")
    );
    assert!(
        !f.command(&[
            "profiles",
            "rollback",
            "qc",
            "--store",
            "data",
            "--current-sha256",
            &previous
        ])
        .output()
        .unwrap()
        .status
        .success()
    );
    assert_eq!(load()["profiles"][0]["sha256"], q.sha256());
    f.ok(&[
        "profiles",
        "rollback",
        "qc",
        "--store",
        "data",
        "--current-sha256",
        &q.sha256(),
    ]);
    let active = load();
    assert_eq!(active["profiles"][0]["sha256"], previous);
    assert_eq!(active["profiles"][1]["sha256"], h.sha256());
    assert!(
        !f.ok(&["--profile-dir", "data", "tone", "models", "8"])
            .contains("Synthetic Drive")
    );
    fs::write(f.0.join(format!("data/{}.json", h.sha256())), b"{}").unwrap();
    assert!(
        !f.command(&["--profile-dir", "data", "profiles", "status"])
            .output()
            .unwrap()
            .status
            .success()
    );
}

#[test]
fn pending_candidate_can_inform_offline_migration_but_cannot_be_selected() {
    for (device, fw, tone) in [
        ("qc", "4.2.0", rigzen_core::tone::EXAMPLE),
        ("h90", "1.13.4.0", rigzen_core::h90::tone::EXAMPLE),
    ] {
        let f = Fixture::empty();
        put(&f, "old", &embedded(device).unwrap());
        fs::write(f.0.join("tone.yaml"), tone).unwrap();
        f.ok(&[
            "profiles",
            "candidate",
            "--from",
            "old",
            "--firmware",
            fw,
            "--out",
            "review",
        ]);
        let report = get(&f.0.join("review"));
        assert_eq!(report["review_status"], "pending");
        let diff = f.json(&["profiles", "diff", "--from", "old", "--to", "review"]);
        assert_eq!(diff["target"]["firmware"], fw);
        assert_eq!(diff["target"]["sha256"], report["target"]["sha256"]);
        let migrate = f.json(&[
            "profiles",
            "migrate",
            "--from",
            "old",
            "--to",
            "review",
            "--tone",
            "tone.yaml",
        ]);
        assert_eq!(migrate["status"], "unchanged");
        assert_eq!(migrate["to_sha256"], diff["target"]["sha256"]);
        f.fail(
            &["--device-profile", "review", "profiles", "status"],
            "invalid device profile",
        );
        save(&f.0.join("proposed"), report["candidate"].clone());
        f.fail(
            &["--device-profile", "proposed", "profiles", "status"],
            "offline comparison",
        );
    }
}
