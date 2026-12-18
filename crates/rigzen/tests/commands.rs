use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
};

fn rigzen() -> Command {
    Command::new(env!("CARGO_BIN_EXE_rigzen"))
}

#[test]
fn cli_rejects_missing_or_conflicting_inputs() {
    for args in [
        &["inspect"][..],
        &["mcp-config"],
        &["mcp-config", "--qc", "missing-source-file.pb"],
        &["compare", "A", "X", "--demo"],
        &["inspect", "--qc", "foreign.json", "--demo"],
    ] {
        let result = rigzen().args(args).output().unwrap();
        assert!(!result.status.success());
        assert!(result.stdout.is_empty());
    }
}

#[test]
fn stdio_negotiates_and_serves_only_snapshot_tools() {
    let output = rigzen().args(["mcp-config", "--demo"]).output().unwrap();
    assert!(output.status.success());
    let config: Value = serde_json::from_slice(&output.stdout).unwrap();
    let server = &config["mcpServers"]["rigzen"];
    let command = std::path::Path::new(server["command"].as_str().unwrap());
    assert!(command.is_absolute());
    assert_eq!(
        command.canonicalize().unwrap(),
        std::path::Path::new(env!("CARGO_BIN_EXE_rigzen"))
            .canonicalize()
            .unwrap()
    );
    assert_eq!(server["args"], json!(["mcp", "--demo"]));
    let mut child = Command::new(command)
        .args(
            server["args"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap()),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut send = |message: Value| {
        writeln!(input, "{message}").unwrap();
        if message.get("id").is_none() {
            return Value::Null;
        }
        let line = lines.next().expect("missing MCP response").unwrap();
        let response: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(response["id"], message["id"]);
        response["result"].clone()
    };
    let hello = send(
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}),
    );
    assert_eq!(hello["serverInfo"]["name"], "rigzen");
    send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
    let list = send(json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}));
    let tools = list["tools"].as_array().unwrap();
    let mut names = tools
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect::<Vec<_>>();
    names.sort();
    assert_eq!(
        names,
        [
            "compare_scenes",
            "draft_h90_patch",
            "draft_qc_patch",
            "draft_recipe",
            "inspect_links",
            "inspect_rig",
            "plan_changes",
            "plan_qc_recall"
        ]
    );
    for tool in tools {
        assert_eq!(tool["annotations"]["readOnlyHint"], true);
        assert!(tool["inputSchema"]["properties"].get("path").is_none());
        assert!(tool["inputSchema"]["properties"].get("capture").is_none());
    }
    let call = |id: u8, name: &str, args: Value| json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":args}});
    let valid = send(call(
        91,
        "plan_qc_recall",
        json!({"setlist":0, "bank":17, "slot":"A", "scene":"H"}),
    ));
    let mapping = rigzen()
        .args([
            "audio",
            "recall-plan",
            "--setlist",
            "0",
            "--bank",
            "17",
            "--slot",
            "A",
            "--scene",
            "H",
        ])
        .output()
        .unwrap();
    assert!(mapping.status.success());
    assert_eq!(
        valid["structuredContent"],
        serde_json::from_slice::<Value>(&mapping.stdout).unwrap()
    );
    let bad = send(call(
        92,
        "plan_qc_recall",
        json!({"setlist":13, "bank":17, "slot":"A"}),
    ));
    assert_eq!(bad["isError"], true);

    for (index, args, query) in [
        (60, vec!["models"], json!({"models":true})),
        (61, vec!["models", "--qc", "46"], json!({"qc_model":46})),
        (
            62,
            vec!["models", "--h90", "Spring"],
            json!({"h90_model":"Spring"}),
        ),
    ] {
        let result = rigzen().args(args).output().unwrap();
        assert!(result.status.success());
        let cli: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(cli["device_write_allowed"], false);
        assert_eq!(
            send(call(index, "inspect_rig", query))["structuredContent"],
            cli
        );
    }
    for bad in [
        json!({"qc_model":0}),
        json!({"models":true,"compact":true}),
        json!({"h90_model":"Room","qc_model":46}),
    ] {
        assert_eq!(send(call(63, "inspect_rig", bad))["isError"], true);
    }
    let info = send(call(3, "inspect_rig", json!({})));
    assert_eq!(info["structuredContent"]["source"], "synthetic_demo");
    let diff = send(call(4, "compare_scenes", json!({"from":"A","to":"B"})));
    let cli = rigzen()
        .args(["compare", "A", "B", "--demo"])
        .output()
        .unwrap();
    assert!(cli.status.success());
    let expected: Value = serde_json::from_slice(&cli.stdout).unwrap();
    assert_eq!(expected["changes"].as_array().unwrap().len(), 1);
    assert_eq!(diff["structuredContent"], expected);
    assert_eq!(
        send(call(20, "draft_h90_patch", json!({})))["isError"],
        true
    );
    let patch = send(call(18, "draft_qc_patch", json!({"scene":"b"})));
    let out = rigzen()
        .args(["qc-patch", "--demo", "--scene", "B"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(patch["structuredContent"], report);
    assert_eq!(report["selected_scene"], "B");
    assert_eq!(report["editable"], false);
    assert!(rigzen_core::recipe::Recipe::parse(&out.stdout).is_err());
    assert_eq!(
        send(call(19, "draft_qc_patch", json!({"scene":"X"})))["isError"],
        true
    );
    let bad = send(call(5, "compare_scenes", json!({"from":"Z","to":"B"})));
    assert_eq!(bad["isError"], true);
    let draft = send(call(6, "draft_recipe", json!({})));
    let yaml = draft["structuredContent"]["recipe"].as_str().unwrap();
    let preview = send(call(7, "plan_changes", json!({"recipe":yaml})));
    assert_eq!(preview["structuredContent"]["unchanged"], 8);
    assert_eq!(preview["structuredContent"]["offline_only"], true);
    assert_eq!(
        send(call(
            8,
            "plan_changes",
            json!({"recipe":"schema: 1\npath: private.yaml"})
        ))["isError"],
        true
    );
    assert_eq!(
        send(call(9, "inspect_links", json!({"channel":1,"first_pc":0})))["isError"],
        true
    );
    assert_eq!(
        send(call(
            40,
            "inspect_rig",
            json!({"rehearse_installation":true})
        ))["isError"],
        true
    );
    assert_eq!(
        send(call(41, "inspect_rig", json!({"h90_slot":1})))["isError"],
        true
    );
    let brief = send(call(10, "inspect_rig", json!({"compact":true})));
    assert_eq!(
        brief["structuredContent"]["qc"]["blocks"][0]["address"],
        "R1C1"
    );
    let selected = send(call(
        11,
        "draft_recipe",
        json!({"block":"R1C1","scene":"B"}),
    ));
    let yaml = selected["structuredContent"]["recipe"].as_str().unwrap();
    let cli = rigzen()
        .args(["recipe", "--demo", "--block", "R1C1", "--scene", "B"])
        .output()
        .unwrap();
    assert!(cli.status.success());
    assert_eq!(yaml.as_bytes(), cli.stdout);
    assert_eq!(yaml.matches("scene:").count(), 1);
    assert!(yaml.contains("scene: B"));
    assert_eq!(
        send(call(12, "plan_changes", json!({"recipe":yaml})))["structuredContent"]["unchanged"],
        1
    );
    for args in [
        json!({"block":"R1C"}),
        json!({"block":"A","scene":"B"}),
        json!({"scene":"Z"}),
        json!({"path":"demo"}),
    ] {
        assert_eq!(send(call(13, "draft_recipe", args))["isError"], true);
    }
    drop(input);
    assert!(child.wait().unwrap().success());
}

#[test]
fn config_paths_with_spaces_remain_one_argument_and_contents_are_private() {
    let dir = std::env::temp_dir().join(format!("rigzen configuration {}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let name = "sample data.hid";
    let mut packet = [0u8; 129];
    packet[..3].copy_from_slice(&[1, 20, 192]);
    packet[3..15].copy_from_slice(b"private-data");
    packet[15] = 10;
    std::fs::write(dir.join(name), packet).unwrap();
    let generate = |format: &str| {
        rigzen()
            .current_dir(&dir)
            .args(["mcp-config", "--hid", name, "--format", format])
            .output()
            .unwrap()
    };
    let json_output = generate("json");
    let toml_output = generate("toml");
    std::fs::remove_file(dir.join(name)).unwrap();
    std::fs::remove_dir(&dir).unwrap();
    assert!(json_output.status.success() && toml_output.status.success());
    let config: Value = serde_json::from_slice(&json_output.stdout).unwrap();
    let server = &config["mcpServers"]["rigzen"];
    let args = server["args"].as_array().unwrap();
    assert_eq!(args.len(), 3);
    let file = std::path::Path::new(args[2].as_str().unwrap());
    assert!(file.is_absolute() && file.ends_with(name));
    let toml = String::from_utf8(toml_output.stdout).unwrap();
    assert!(toml.starts_with("[mcp_servers.rigzen]\n"));
    assert!(toml.contains(&format!("args = {}", server["args"])));
    assert!(!toml.contains("private-data") && !config.to_string().contains("private-data"));
}
