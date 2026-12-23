//! Exercise independent CLI and stdio sessions with the same musical intent.
//! Only the CLI owns the tone file. Neither process receives device options.
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, Command, Output, Stdio},
};

#[path = "tone_iteration/h90_manual.rs"]
mod h90_manual;
#[path = "tone_iteration/manual.rs"]
mod manual;
#[path = "tone_iteration/stereo.rs"]
mod stereo;

fn tone(dir: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rigzen"));
    cmd.current_dir(dir).arg("tone");
    cmd
}

fn report(result: Output) -> Value {
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    serde_json::from_slice(&result.stdout).unwrap()
}

fn assistant(dir: &Path, options: &[&str]) -> (Child, impl FnMut(&str, Value) -> Value) {
    let mut server = tone(dir)
        .arg("mcp")
        .args(options)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = server.stdin.take().unwrap();
    let mut output = BufReader::new(server.stdout.take().unwrap()).lines();
    let mut id = 0;
    let mut request = move |method: &str, params: Value| {
        id += 1;
        let mut message = json!({"jsonrpc":"2.0","method":method,"params":params});
        if method == "notifications/initialized" {
            writeln!(input, "{message}").unwrap();
            return Value::Null;
        }
        message["id"] = id.into();
        writeln!(input, "{message}").unwrap();
        let reply: Value = serde_json::from_str(&output.next().unwrap().unwrap()).unwrap();
        assert_eq!(reply["id"], id);
        assert!(reply.get("error").is_none(), "{reply}");
        reply["result"].clone()
    };
    request(
        "initialize",
        json!({"protocolVersion":"2025-06-18","capabilities":{},
        "clientInfo":{"name":"iteration","version":"1"}}),
    );
    request("notifications/initialized", json!({}));
    let call = move |tool: &str, args: Value| {
        let result = request("tools/call", json!({"name":tool,"arguments":args}));
        assert_eq!(
            result["isError"] == true,
            result["structuredContent"].get("error").is_some(),
            "{tool}: {result}"
        );
        result["structuredContent"].clone()
    };
    (server, call)
}

#[test]
fn yaml_and_json_share_a_plan_and_rejected_revisions_leave_the_grid_intact() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("tone-iteration-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let file = dir.join("sound.yaml");
    let run = |action: &str| {
        tone(&dir)
            .args([action, "sound.yaml", "--simulate", "--session", "work"])
            .output()
            .unwrap()
    };
    let cli = |action: &str| report(run(action));
    let (mut server, mut call) = assistant(&dir, &[]);
    let yaml = r#"format: rigzen.tone
version: 1
name: Chime
blocks:
  R1C1: {id: 6012, controls: {"DELAY TIME L (ms)": 300}}
  R1C5: {id: 16005, controls: {"LEVEL (dB)": -6}}
"#;
    let mut json = json!({"name":"Chime","blocks":{
        "R1C5":{"controls":{"LEVEL (dB)":-6.0},"id":16005},
        "R1C1":{"controls":{"DELAY TIME L (ms)":300.0,"SYNC L":false},"id":6012}
    },"format":"rigzen.tone","version":1});
    let mut working = Value::Null;
    for n in 0..3 {
        // Present equivalent numbers in opposite formats. The final request
        // is the short display value from the previous readback.
        let value = [300., 320.000001, 320.][n];
        json["blocks"]["R1C1"]["controls"]["DELAY TIME L (ms)"] = value.into();
        fs::write(&file, yaml.replace("300", &value.to_string())).unwrap();
        let mut preview = call("tone_preview", json!({"definition":json.to_string()}));
        assert!(
            preview.as_object_mut().unwrap().remove("yaml").is_some(),
            "{preview}"
        );
        assert_eq!(cli("preview"), preview);
        let applied = call("tone_apply", json!({"preview_id":preview["preview_id"]}));
        assert_eq!(cli("apply"), applied);
        assert_eq!(applied["saved"], false);
        assert_eq!(applied["device_access"], false);
        assert_eq!(applied["h90_required"], false);
        if n > 0 {
            assert_eq!(applied["placement"], json!([]));
            assert_eq!(applied["rebuild"], false);
            assert_eq!(applied["preset_switches"], 0);
            assert_eq!(applied["saves"], 0);
        }
        if n == 1 {
            assert_eq!(applied["request_count"], 1);
            assert_eq!(applied["changes"][0]["control"], "DELAY TIME L (ms)");
            assert_eq!(applied["changes"][0]["value"], 320.);
        } else if n == 2 {
            assert_eq!(applied["request_count"], 0);
            assert_eq!(applied["working_sha256"], working["working_sha256"]);
        }
        working = applied;
    }
    let status = call("tone_status", json!({}));
    let count = || fs::read_dir(dir.join("work")).unwrap().count();
    let before = count();
    let id = status["definition_id"].as_str().unwrap();
    let accept = |expected: &str, out: &str| {
        tone(&dir)
            .args([
                "resolve",
                "--session",
                "work",
                "--definition-id",
                expected,
                "--out",
                out,
            ])
            .output()
            .unwrap()
    };
    assert!(!accept("wrong", "accepted.yaml").status.success());
    assert!(!dir.join("accepted.yaml").exists());
    assert!(!accept(id, "work/bad.yaml").status.success());
    let mut resolved = call("tone_resolve", json!({"definition_id":id}));
    let cli_result = report(accept(id, "accepted.yaml"));
    let expected = resolved
        .as_object_mut()
        .unwrap()
        .remove("yaml")
        .expect("complete YAML");
    assert_eq!(cli_result, resolved);
    assert_eq!(
        cli_result["reconstruction"]["native_sha256"]["qc"],
        working["working_sha256"]
    );
    assert_eq!(cli_result["saved_on_device"], false);
    assert!(!accept(id, "accepted.yaml").status.success());
    let accepted = fs::read_to_string(dir.join("accepted.yaml")).unwrap();
    assert_eq!(accepted, expected);
    assert_eq!(count(), before);
    let stale = call(
        "tone_adjust",
        json!({"at":"R1C5","control":"LEVEL (dB)","value":-8}),
    );
    assert!(
        call("tone_resolve", json!({"definition_id":id}))
            .get("error")
            .is_some()
    );
    for bad in [
        json!({"DELAY TIME L (ms)":"310"}),
        json!({"DELAY TIME L (s)":0.310}),
        json!({"DELAY TIME L (ms)":310, "SYNC L":true}),
        json!({"DELAY TIME L (ms)":{"A":310}}),
        json!({"SYNC NOTE L":"1/4"}),
        json!({"DELAY TIME L (ms)":6001}),
    ] {
        let mut mixed = json.clone();
        mixed["blocks"]["R1C5"]["controls"]["LEVEL (dB)"] = (-8).into();
        mixed["blocks"]["R1C1"]["controls"] = bad;
        fs::write(&file, mixed.to_string()).unwrap();
        let result = call("tone_preview", json!({"definition":mixed.to_string()}));
        assert!(result.get("error").is_some(), "{result}");
        assert!(!run("apply").status.success());
    }
    let blocked = call("tone_apply", json!({"preview_id":stale["preview_id"]}));
    assert!(blocked.get("error").is_some());
    assert_eq!(call("tone_status", json!({})), status);
    fs::write(&file, json.to_string()).unwrap();
    let repeated = cli("apply");
    assert_eq!(repeated["request_count"], 0);
    assert_eq!(repeated["working_sha256"], working["working_sha256"]);
    assert_eq!(before, count());

    let mut saved = call(
        "tone_save",
        json!({"definition_id":working["definition_id"]}),
    );
    saved.as_object_mut().unwrap().remove("yaml");
    assert_eq!(cli("save"), saved);
    assert_eq!(saved["simulated_creates"], 1);
    assert_eq!(saved["saved_on_device"], false);
    assert!(!run("save").status.success());
    drop(call);
    assert!(server.wait().unwrap().success());
    // Destroy all editing state and start a new assistant with only the
    // accepted source. A second application must leave the receiver alone.
    fs::remove_dir_all(dir.join("work")).unwrap();
    fs::remove_file(file).unwrap();
    let (mut replacement, mut fresh) = assistant(&dir, &[]);
    let replay = report(
        tone(&dir)
            .args(["rehearse", "accepted.yaml"])
            .output()
            .unwrap(),
    );
    assert_eq!(
        replay,
        fresh("tone_rehearse", json!({"definition":accepted}))
    );
    assert_eq!(replay["qc_sha256"], working["working_sha256"]);
    assert_eq!(replay["first"]["creates"], 1);
    assert_eq!(replay["repeat"]["configuration_operations"], 0);
    assert_eq!(replay["repeat"]["creates"], 0);
    assert_eq!(replay["device_access"], false);
    assert!(
        !tone(&dir)
            .args(["rehearse", "accepted.yaml", "--coros", "0.0.0"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(
        fresh(
            "tone_rehearse",
            json!({"definition":accepted,"coros":"0.0.0"})
        )
        .get("error")
        .is_some()
    );
    drop(fresh);
    assert!(replacement.wait().unwrap().success());
    fs::remove_dir_all(dir).unwrap();
}
