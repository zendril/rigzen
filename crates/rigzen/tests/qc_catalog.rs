//! A synthetic ModelRepo, a recorded reply and a real offline stdio exchange.
use flate2::{Compression, GzBuilder};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
};

#[path = "qc_catalog/chain.rs"]
mod chain;
#[path = "qc_catalog/inventory.rs"]
mod inventory;

fn rigzen() -> Command {
    Command::new(env!("CARGO_BIN_EXE_rigzen"))
}

#[test]
fn isolated_structural_trial_rejects_mixed_plans_before_opening_a_capture() {
    for args in [
        &["--structure", "swap"][..],
        &["--parallel"],
        &["--parallel", "--id", "10"],
        &["--parallel", "--tone", "unused"],
        &["--parallel", "--extended"],
        &["--parallel", "--clear-only"],
        &[
            "--parallel",
            "--structure",
            "replace",
            "--evidence",
            "unused",
        ],
        &["--parallel", "--structure", "remove", "--id", "10"],
        &["--structure", "move", "--id", "10"],
        &["--structure", "remove", "--extended"],
        &["--structure", "replace", "--discard-existing"],
        &["--structure", "move", "--tone", "unused"],
        &[
            "--structure",
            "move",
            "--mic-map",
            "unused",
            "--id",
            "12079",
        ],
        &["--mic-map", "unused"],
        &["--mic-map", "unused", "--id", "12079", "--extended"],
        &["--structure", "replace", "--execute", "--muted"],
    ] {
        let result = rigzen()
            .args([
                "qc-catalog",
                "verify",
                "--capture",
                "unused",
                "--spare",
                "7",
            ])
            .args(args)
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(2), "{args:?}");
    }
}

fn repository() -> Vec<u8> {
    let xml=br#"<?xml version="1.0" ?><Models><Category id="1" name="Test"><Model blob="opaque" id="50123" name="Demo"><Parameter defaultValue="1" max="10" min="0" name="Gain" type="float" units=""/></Model><Model id="16005" name="Gain"><Parameter max="12" min="-60" name="LEVEL" skew="3.8018" steps="500" type="float" units="dB"/><Parameter max="1" min="-1" name="PAN" type="float" units=""/><Parameter max="1" min="0" name="PHASE INVERT" stepNames="Normal,Inverted" steps="2" type="switch"/></Model></Category></Models>"#;
    let mut tar = vec![0u8; 1536 + xml.len().next_multiple_of(512)];
    tar[..13].copy_from_slice(b"ModelRepo.xml");
    tar[124..135].copy_from_slice(format!("{:011o}", xml.len()).as_bytes());
    tar[156] = b'0';
    tar[257..265].copy_from_slice(b"ustar\x0000");
    tar[148..156].fill(b' ');
    let sum: usize = tar[..512].iter().map(|n| usize::from(*n)).sum();
    tar[148..154].copy_from_slice(format!("{sum:06o}").as_bytes());
    tar[512..512 + xml.len()].copy_from_slice(xml);
    let mut w = GzBuilder::new()
        .operating_system(3)
        .write(Vec::new(), Compression::default());
    w.write_all(&tar).unwrap();
    w.finish().unwrap()
}

fn recording(raw: &[u8]) -> Vec<u8> {
    assert!((128..16384).contains(&raw.len()));
    let mut msg = vec![8, 1, 26, (raw.len() as u8) | 128, (raw.len() >> 7) as u8];
    msg.extend(raw);
    msg.extend([51, 0, 0, 0, 0, 0, 0, 0]);
    let mut out = vec![];
    for (i, part) in msg.chunks(126).enumerate() {
        let mut r = [0u8; 129];
        r[0] = 1;
        r[1] = part.len() as u8;
        if i == 0 {
            r[2] |= 64;
        }
        if (i + 1) * 126 >= msg.len() {
            r[2] |= 128;
        }
        r[3..3 + part.len()].copy_from_slice(part);
        out.extend(r);
    }
    out
}

#[test]
fn recorded_discovery_matches_cli_and_offline_mcp() {
    let dir = std::env::temp_dir().join(format!("rigzen-catalog-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let raw = repository();
    let hid = recording(&raw);
    fs::write(dir.join("sample.hid"), &hid).unwrap();
    fs::write(dir.join("repo"), &raw).unwrap();
    let run = |args: &[&str]| {
        rigzen()
            .current_dir(&dir)
            .arg("qc-catalog")
            .args(args)
            .output()
            .unwrap()
    };
    let import = |out: &str| {
        run(&[
            "import",
            "--hid",
            "sample.hid",
            "--firmware",
            "4.1.0",
            "--out",
            out,
        ])
    };
    assert!(import("one.json").status.success());
    assert!(!import("one.json").status.success());
    assert!(
        run(&[
            "import",
            "--repo",
            "repo",
            "--firmware",
            "4.1.0",
            "--out",
            "two.json"
        ])
        .status
        .success()
    );
    assert_eq!(
        fs::read(dir.join("one.json")).unwrap(),
        fs::read(dir.join("two.json")).unwrap()
    );
    assert!(
        !fs::read_to_string(dir.join("one.json"))
            .unwrap()
            .contains("opaque")
    );
    assert!(
        !run(&["import", "--repo", "repo", "--out", "bad"])
            .status
            .success()
    );
    let mut host = hid.clone();
    for report in host.chunks_mut(129) {
        report[0] = 2;
    }
    for bad in [host, hid.repeat(2), hid[..hid.len() - 1].to_vec()] {
        fs::write(dir.join("sample.hid"), bad).unwrap();
        assert!(!import("bad").status.success());
        assert!(!dir.join("bad").exists());
    }
    let show = run(&["show", "one.json", "--id", "50123"]);
    let expected: Value = serde_json::from_slice(&show.stdout).unwrap();
    assert_eq!(expected["model"]["controls"][0]["default"], "1");
    assert_eq!(expected["model"]["status"], "unreviewed");
    let matrix = [
        "regression",
        "--catalog",
        "one.json",
        "--expect-models",
        "2",
    ];
    let result = run(&matrix);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let counts: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(counts["grid_models"], 2);
    assert_eq!(counts["generated_controls"], 1);
    assert_eq!(counts["device_access"], false);
    assert_eq!(counts["working_plans"], 0);
    assert_eq!(counts["mixed_grids"], 1);
    assert!(
        !run(&[
            "regression",
            "--catalog",
            "one.json",
            "--expect-models",
            "3"
        ])
        .status
        .success()
    );
    assert!(!run(&[&matrix[..], &["--device"]].concat()).status.success());
    assert!(
        !run(&[&matrix[..], &["--evidence", "unavailable"]].concat())
            .status
            .success()
    );
    assert!(
        !run(&["show", "one.json", "--id", "50123", "--search", "Demo"])
            .status
            .success()
    );
    let mut child = rigzen()
        .args(["tone", "mcp", "--catalog", "one.json"])
        .current_dir(&dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut replies = Vec::new();
    let call = |id, arguments: Value| json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":"tone_catalog","arguments":arguments}});
    for msg in [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        call(2, json!({"id":50123})),
        call(3, json!({"id":50123,"search":"Demo"})),
        call(4, json!({"path":"two.json"})),
    ] {
        writeln!(input, "{msg}").unwrap();
        if msg.get("id").is_some() {
            replies.push(serde_json::from_str::<Value>(&lines.next().unwrap().unwrap()).unwrap());
        }
    }
    let mut seq = 4;
    let mut tool = |name: &str, args: Value, ok: bool| {
        seq += 1;
        let msg = json!({"jsonrpc":"2.0","id":seq,"method":"tools/call","params":{"name":name,"arguments":args}});
        writeln!(input, "{msg}").unwrap();
        let reply: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
        assert_eq!(reply["id"], seq);
        assert_eq!(reply["result"]["isError"] != true, ok, "{reply}");
        reply["result"]["structuredContent"].clone()
    };
    let cli = |args: &[&str]| {
        let out = rigzen()
            .current_dir(&dir)
            .arg("tone")
            .args(args)
            .args(["--catalog", "one.json"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let discovered = tool("tone_models", json!({"id":50123}), true);
    assert_eq!(discovered, cli(&["models", "50123"]));
    assert_eq!(discovered["models"][0]["bypass"]["scenes"], false);
    assert_eq!(
        discovered["models"][0]["catalog_session"]["scene_bypass"],
        false
    );
    let definition = "format: rigzen.tone\nversion: 1\nname: Test\nblocks:\n  R1C1: {id: 50123, controls: {Gain: 3}}";
    let checked = tool("tone_check", json!({"definition":definition}), true);
    fs::write(dir.join("tone.yaml"), checked["yaml"].as_str().unwrap()).unwrap();
    let check = cli(&["check", "tone.yaml"]);
    assert_eq!(check["definition_id"], checked["definition_id"]);
    assert!(
        !rigzen()
            .current_dir(&dir)
            .args(["tone", "check", "tone.yaml"])
            .output()
            .unwrap()
            .status
            .success()
    );
    let refusal = tool(
        "tone_check",
        json!({"definition":checked["yaml"],"reviewed":true}),
        false,
    );
    assert!(refusal["error"].as_str().unwrap().contains("R1C1"));
    let denied = rigzen()
        .current_dir(&dir)
        .args([
            "tone",
            "check",
            "tone.yaml",
            "--catalog",
            "one.json",
            "--reviewed",
            "--yaml",
        ])
        .output()
        .unwrap();
    assert!(!denied.status.success() && denied.stdout.is_empty());

    // A registered gain uses the exact standalone parser on a distinct path.
    let eligible = "format: rigzen.tone\nversion: 1\nname: Test\nblocks:\n  R1C2: {id: 16005, controls: {\"LEVEL (dB)\": -4.5}}";
    let draft = tool("tone_check", json!({"definition":eligible}), true);
    let original = draft["yaml"].as_str().unwrap();
    assert!(original.contains("catalog_sha256"));
    fs::write(dir.join("eligible.yaml"), original).unwrap();
    let reviewed = tool(
        "tone_check",
        json!({"definition":original,"reviewed":true}),
        true,
    );
    assert_eq!(reviewed, cli(&["check", "eligible.yaml", "--reviewed"]));
    assert_eq!(reviewed["source_definition_id"], draft["definition_id"]);
    assert_eq!(reviewed["device_write_allowed"], false);
    assert_eq!(reviewed["target_checked"], false);
    assert_eq!(reviewed["requires_new_preview"], true);
    let yaml = rigzen()
        .current_dir(&dir)
        .args([
            "tone",
            "check",
            "eligible.yaml",
            "--catalog",
            "one.json",
            "--reviewed",
            "--yaml",
        ])
        .output()
        .unwrap();
    assert!(yaml.status.success());
    let standalone = String::from_utf8(yaml.stdout).unwrap();
    assert_eq!(reviewed["yaml"], standalone);
    assert!(!standalone.contains("catalog_sha256"));
    assert_eq!(
        fs::read_to_string(dir.join("eligible.yaml")).unwrap(),
        original
    );
    fs::write(dir.join("ready.yaml"), standalone).unwrap();
    let receiver = rigzen()
        .current_dir(&dir)
        .args(["tone", "preview", "ready.yaml"])
        .output()
        .unwrap();
    assert!(
        receiver.status.success(),
        "{}",
        String::from_utf8_lossy(&receiver.stderr)
    );
    let preview: Value = serde_json::from_slice(&receiver.stdout).unwrap();
    assert_eq!(preview["definition_id"], reviewed["definition_id"]);
    assert_eq!(preview["can_apply"], true);
    assert_eq!(preview["device_access"], false);
    assert_eq!(preview["insertions"], 1);

    let preview = tool("tone_preview", json!({"definition":definition}), true);
    assert_eq!(
        preview["preview_id"],
        cli(&["preview", "tone.yaml"])["preview_id"]
    );
    let approval = json!({"preview_id":preview["preview_id"]});
    let applied = tool("tone_apply", approval.clone(), true);
    assert_eq!(
        applied,
        cli(&["apply", "tone.yaml", "--session", "grid", "--simulate"])
    );
    assert_eq!(applied["mode"], "catalog_draft");
    assert_eq!(applied["device_write_allowed"], false);
    tool("tone_apply", approval, false);
    // A shared draft flag on a generated model does not grant scene bypass.
    tool(
        "tone_adjust",
        json!({"at":"R1C1","control":"bypass","scene":"B","value":true}),
        false,
    );
    let rejected = rigzen()
        .current_dir(&dir)
        .args([
            "tone",
            "adjust",
            "tone.yaml",
            "--catalog",
            "one.json",
            "--at",
            "R1C1",
            "--control",
            "bypass",
            "--scene",
            "B",
            "--value",
            "true",
        ])
        .output()
        .unwrap();
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("unsupported bypass"));
    let decimal = json!({"format":"rigzen.tone","version":1,"name":"Test",
        "blocks":{"R1C1":{"id":50123,"controls":{"Gain":3.0}}}});
    fs::write(dir.join("tone.json"), decimal.to_string()).unwrap();
    let same = tool(
        "tone_adjust",
        json!({"at":"R1C1","control":"Gain","value":3.0}),
        true,
    );
    assert_eq!(same["definition_id"], checked["definition_id"]);
    assert_eq!(same["yaml"], checked["yaml"]);
    assert_eq!(same["change_count"], 0);
    let unchanged = tool("tone_apply", json!({"preview_id":same["preview_id"]}), true);
    assert_eq!(
        unchanged,
        cli(&["apply", "tone.json", "--session", "grid", "--simulate"])
    );
    assert_eq!(unchanged["revision"], applied["revision"]);
    assert_eq!(unchanged["request_count"], 0);
    assert_eq!(fs::read_dir(dir.join("grid")).unwrap().count(), 1);
    tool(
        "tone_adjust",
        json!({"at":"R1C1","control":"Gain","value":"4.5"}),
        false,
    );
    let adjust = [
        "adjust",
        "tone.json",
        "--at",
        "R1C1",
        "--control",
        "Gain",
        "--value",
    ];
    for value in ["11", r#""4.5""#] {
        assert!(
            !rigzen()
                .current_dir(&dir)
                .arg("tone")
                .args(adjust)
                .args([value, "--catalog", "one.json"])
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    tool(
        "tone_adjust",
        json!({"at":"R1C1","control":"Gain","value":11}),
        false,
    );
    let edit = tool(
        "tone_adjust",
        json!({"at":"R1C1","control":"Gain","value":4.5}),
        true,
    );
    assert_eq!(edit["change_count"], 1);
    assert_eq!(edit["insertions"], 0);
    let updated = cli(&[&adjust[..], &["4.5"]].concat());
    assert_eq!(updated["definition_id"], edit["definition_id"]);
    assert_eq!(updated["yaml"], edit["yaml"]);
    assert_eq!(updated["device_write_allowed"], false);
    assert_eq!(
        fs::read_to_string(dir.join("tone.json")).unwrap(),
        decimal.to_string()
    );
    fs::write(dir.join("tone.yaml"), edit["yaml"].as_str().unwrap()).unwrap();
    let revision = tool("tone_apply", json!({"preview_id":edit["preview_id"]}), true);
    let apply = ["apply", "tone.yaml", "--session", "grid", "--simulate"];
    assert_eq!(revision, cli(&apply));
    assert_eq!(cli(&apply)["change_count"], 0);
    assert_eq!(fs::read_dir(dir.join("grid")).unwrap().count(), 2);
    mixed_catalog_revision(&dir, &cli, &mut tool);
    chain::proposals(&dir, &cli, &mut tool);
    chain::parallel(&dir, &cli, &mut tool);
    let status = tool("tone_status", json!({}), true);
    assert_eq!(
        status["definition"],
        cli(&["status", "--session", "grid"])["definition"]
    );
    let saved = tool(
        "tone_save",
        json!({"definition_id":status["definition_id"]}),
        true,
    );
    assert_eq!(saved["saved_on_device"], false);
    assert_eq!(
        cli(&["save", "tone.yaml", "--session", "grid", "--simulate"])["draft_roundtrip_matches"],
        true
    );
    tool("tone_preview", json!({"definition":definition}), false);
    drop(input);
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let result = |id: i32| &replies.iter().find(|v| v["id"] == id).unwrap()["result"];
    assert_eq!(result(2)["structuredContent"], expected);
    assert_eq!(result(3)["isError"], true);
    assert!(
        result(4)["isError"] == true
            || replies
                .iter()
                .any(|v| v["id"] == 4 && v.get("error").is_some())
    );
    fs::remove_dir_all(dir).unwrap();
}

// Keep one session while adding a registered block beside the generated one.
// Both front ends must accept or reject the complete revision atomically.
fn mixed_catalog_revision(
    dir: &std::path::Path,
    cli: &impl Fn(&[&str]) -> Value,
    tool: &mut impl FnMut(&str, Value, bool) -> Value,
) {
    let models = tool("tone_models", json!({}), true);
    assert_eq!(models, cli(&["models"]));
    assert_eq!(models["models"].as_array().unwrap().len(), 2);
    for row in models["models"].as_array().unwrap() {
        assert_eq!(row["catalog_session"]["eligible"], false);
        assert!(row["catalog_session"].get("session_candidate").is_none());
    }
    assert_eq!(
        tool("tone_models", json!({"id":16005}), true),
        cli(&["models", "16005"])
    );
    let mixed = json!({"format":"rigzen.tone", "version":1, "name":"Test", "blocks":{
        "R1C1":{"id":50123,"controls":{"Gain":4.5}},
        "R1C2":{"id":16005,"controls":{"LEVEL (dB)":-4.5}}
    }});
    let plan = tool(
        "tone_preview",
        json!({"definition":mixed.to_string()}),
        true,
    );
    assert_eq!(plan["insertions"], 1);
    fs::write(dir.join("tone.yaml"), plan["yaml"].as_str().unwrap()).unwrap();
    let preview = ["preview", "tone.yaml", "--session", "grid"];
    let apply = [
        "apply",
        "tone.yaml",
        "--session",
        "grid",
        "--simulate",
        "--approve",
    ];
    let old = plan["preview_id"].as_str().unwrap();
    assert_eq!(cli(&preview)["preview_id"], old);
    let accepted = tool("tone_apply", json!({"preview_id":old}), true);
    assert_eq!(accepted, cli(&[&apply[..], &[old]].concat()));

    let blocked = |args: &[&str]| {
        let out = rigzen()
            .current_dir(dir)
            .arg("tone")
            .args(args)
            .args(["--catalog", "one.json"])
            .output()
            .unwrap();
        assert!(!out.status.success() && out.stdout.is_empty());
    };
    let changes = json!([
        {"at":"R1C1","control":"Gain","value":6.25},
        {"at":"R1C2","control":"LEVEL (dB)","value":-7.25}
    ]);
    let stage = tool("tone_adjust", json!({"changes":changes}), true);
    let mut invalid = changes.clone();
    invalid[1]["value"] = 13.into();
    tool("tone_adjust", json!({"changes":invalid}), false);
    tool(
        "tone_apply",
        json!({"preview_id":stage["preview_id"]}),
        false,
    );
    blocked(&["adjust", "tone.yaml", "--changes", &invalid.to_string()]);
    assert_eq!(
        tool("tone_status", json!({}), true)["definition_id"],
        accepted["definition_id"]
    );

    let revised = tool("tone_adjust", json!({"changes":changes}), true);
    let update = cli(&["adjust", "tone.yaml", "--changes", &changes.to_string()]);
    assert_eq!(update["yaml"], revised["yaml"]);
    assert_eq!(revised["change_count"], 2);
    assert_eq!(revised["insertions"], 0);
    fs::write(dir.join("tone.yaml"), update["yaml"].as_str().unwrap()).unwrap();
    assert_eq!(cli(&preview)["preview_id"], revised["preview_id"]);
    blocked(&[&apply[..], &[old]].concat());
    assert_eq!(
        cli(&["status", "--session", "grid"])["definition_id"],
        accepted["definition_id"]
    );
    let id = revised["preview_id"].as_str().unwrap();
    let result = tool("tone_apply", json!({"preview_id":id}), true);
    assert_eq!(result, cli(&[&apply[..], &[id]].concat()));
    assert_eq!(cli(&preview)["change_count"], 0);
}

#[test]
fn catalog_journal_requires_exclusive_access_and_never_resumes_a_partial_attempt() {
    let dir = std::env::temp_dir().join(format!("rigzen-catalog-journal-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("repo"), repository()).unwrap();
    assert!(
        rigzen()
            .current_dir(&dir)
            .args([
                "qc-catalog",
                "import",
                "--repo",
                "repo",
                "--firmware",
                "4.1.0",
                "--out",
                "catalog.json"
            ])
            .output()
            .unwrap()
            .status
            .success()
    );
    let file = "format: rigzen.tone\nversion: 1\nname: Test\nblocks:\n  R1C1: {id: 50123, controls: {Gain: 3}}";
    fs::write(dir.join("test.yaml"), file).unwrap();
    let session = dir.join("trial");
    fs::create_dir(&session).unwrap();
    fs::write(session.join("session.lock"), []).unwrap();
    fs::write(
        session.join("catalog-start.json"),
        r#"{"position":8,"start_id":"synthetic"}"#,
    )
    .unwrap();
    fs::create_dir(session.join("switch")).unwrap();
    let call = |args: &[&str]| {
        rigzen()
            .current_dir(&dir)
            .arg("tone")
            .args(args)
            .args(["--catalog", "catalog.json", "--session", "trial"])
            .output()
            .unwrap()
    };
    let lock = fs::File::open(session.join("session.lock")).unwrap();
    lock.try_lock().unwrap();
    let blocked = call(&["status"]);
    assert!(!blocked.status.success() && blocked.stdout.is_empty());
    drop(lock);
    let interrupted = call(&["status"]);
    assert!(!interrupted.status.success());
    let result: Value = serde_json::from_slice(&interrupted.stdout).unwrap();
    assert_eq!(result["format"], "rigzen.tone.interrupted");
    assert_eq!(result["phase"], "switch");
    assert_eq!(result["current_grid_known"], false);
    assert_eq!(result["automatic_retry"], false);
    assert!(result["saved"].is_null());
    for args in [
        &["apply", "test.yaml", "--approve", "synthetic"][..],
        &["apply", "test.yaml", "--simulate"],
        &["save", "test.yaml"],
        &["discard", "test.yaml"],
        &["discard", "test.yaml", "--simulate"],
        &["discard", "test.yaml", "--approve", "synthetic"],
        &["confirm", "test.yaml"],
        &["confirm", "test.yaml", "--simulate"],
        &["confirm", "test.yaml", "--device", "--approve", "synthetic"],
        &["confirm", "test.yaml", "--device", "--position", "8"],
        &["confirm", "test.yaml", "--device", "--muted"],
        &["confirm", "test.yaml", "--device"],
        &["preview", "test.yaml", "--headphones-off"],
    ] {
        assert!(!call(args).status.success(), "{args:?}");
    }
    assert_eq!(fs::read_dir(&session).unwrap().count(), 3);
    assert_eq!(fs::read_dir(session.join("switch")).unwrap().count(), 0);
    fs::remove_dir_all(dir).unwrap();
}
