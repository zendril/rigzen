//! Generated audio only. No driver lookup, live playback or external fixtures.
use rigzen_core::{audio, digest};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

struct TestFolder(PathBuf);

impl TestFolder {
    fn new(name: &str) -> Self {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("rigzen-audio-{}-{now}-{name}", std::process::id()));
        fs::create_dir(&path).unwrap();
        fs::write(path.join("di.wav"), audio::demo_reference()).unwrap();
        Self(path)
    }
    fn command(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_rigzen"));
        cmd.current_dir(&self.0);
        cmd
    }
    fn ok(&self, args: &[&str]) -> Value {
        let result = self.command().args(args).output().unwrap();
        assert!(
            result.status.success(),
            "{args:?} {}",
            String::from_utf8_lossy(&result.stderr)
        );
        serde_json::from_slice(&result.stdout).unwrap()
    }
    fn fails(&self, args: &[&str]) {
        let result = self.command().args(args).output().unwrap();
        assert!(!result.status.success(), "{args:?}");
        assert!(result.stdout.is_empty());
    }
}

impl Drop for TestFolder {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn route_checks_cannot_be_combined_with_a_routing_rehearsal() {
    let dir = TestFolder::new("route-check");
    let output = dir
        .command()
        .args([
            "audio",
            "sweep",
            "di.wav",
            "--inventory",
            "unused",
            "--pass",
            "Studio:1A:A",
            "--pass",
            "Studio:1B:A",
            "--check-routes",
            "--rehearse",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("cannot be used with"));
}

#[test]
fn preview_and_daw_export_use_the_same_plan_and_never_overwrite() {
    let dir = TestFolder::new("preview");
    let args = ["audio", "measure", "di.wav", "--pass", "A", "--pass", "B"];
    let preview = dir.ok(&args);
    assert_eq!(preview["device_opened"], false);
    assert_eq!(preview["signal"]["playback_channel"], 5);
    assert_eq!(preview["signal"]["return_channels"], json!([7, 8]));
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
    let export = ["audio", "prepare", "di.wav", "--out", "send.wav"];
    assert_eq!(dir.ok(&export), preview["signal"]);
    assert_eq!(
        digest(&fs::read(dir.0.join("send.wav")).unwrap()),
        preview["signal"]["send_wav_sha256"]
    );
    dir.fails(&export);
    dir.fails(&[&args[..], &["--out", "no-execute"]].concat());
    dir.fails(&[&args[..], &["--execute"]].concat());
    // Piped stdin and stderr cannot authorize a driver lookup or a pass.
    dir.fails(&[&args[..], &["--execute", "--out", "forbidden"]].concat());
    assert!(!dir.0.join("forbidden").exists());
    dir.fails(&["audio", "measure", "di.wav", "--pass", "A", "--pass", "a"]);
}

#[test]
fn sessions_remeasure_and_fail_closed_on_partial_files() {
    let dir = TestFolder::new("sessions");
    let demo = dir.ok(&["audio", "demo", "--out", "demo"]);
    assert_eq!(demo["origin"], "synthetic");
    assert_eq!(demo["passes"].as_array().unwrap().len(), 3);
    let args = [
        "audio",
        "import",
        "di.wav",
        "--pass",
        "A",
        "--take",
        "demo/pass-01.wav",
        "--pass",
        "B",
        "--take",
        "demo/pass-03.wav",
        "--out",
        "test",
    ];
    let report = dir.ok(&args);
    assert_eq!(report["origin"], "imported");
    assert_eq!(
        report["differences"][0]["change_lu"],
        demo["differences"][1]["change_lu"]
    );
    dir.fails(&args);
    fs::write(dir.0.join("test/report.json"), b"{\"bogus\":true}").unwrap();
    assert_eq!(report, dir.ok(&["audio", "compare", "test"]));
    let page = fs::read_to_string(dir.0.join("test/rigzen-levels.html")).unwrap();
    assert!(page.contains("Imported WAVs"));
    assert!(!page.contains("<script") && !page.contains("<audio"));
    assert!(page.contains("−70") && page.contains("-6.0"));
    let mut bad = args;
    bad[10] = "di.wav";
    bad[12] = "partial";
    dir.fails(&bad);
    assert!(!dir.0.join("partial/session.json").exists());
    dir.fails(&["audio", "compare", "partial"]);
    let manifest = dir.0.join("test/session.json");
    let bytes = fs::read(&manifest).unwrap();
    for (field, bad) in [
        ("version", json!(99)),
        ("attenuation_db", json!(3)),
        ("reference_sha256", json!("bad")),
        ("extra", json!(true)),
    ] {
        let mut value: Value = serde_json::from_slice(&bytes).unwrap();
        value[field] = bad;
        fs::write(&manifest, serde_json::to_vec(&value).unwrap()).unwrap();
        dir.fails(&["audio", "compare", "test"]);
    }
    fs::write(&manifest, &bytes).unwrap();
    fs::write(dir.0.join("test/pass-01.wav"), b"edited").unwrap();
    for args in [
        ["audio", "compare", "test"].as_slice(),
        &["inspect", "--audio", "test"],
        &["summary", "--audio", "test"],
        &["mcp-config", "--audio", "test"],
        &["mcp", "--audio", "test"],
    ] {
        dir.fails(args);
    }
}

#[test]
fn cli_and_mcp_use_the_same_immutable_offline_measurements() {
    let dir = TestFolder::new("mcp");
    let report = dir.ok(&["audio", "demo", "--out", "my test"]);
    let compact = dir.ok(&["summary", "--audio", "my test"]);
    assert_eq!(compact["source"], "audio_session");
    assert_eq!(compact["audio"]["differences"], report["differences"]);
    let config = dir.ok(&["mcp-config", "--demo", "--audio", "my test"]);
    let args = config["mcpServers"]["rigzen"]["args"].as_array().unwrap();
    assert_eq!(args[2], "--audio");
    assert!(std::path::Path::new(args[3].as_str().unwrap()).is_absolute());
    let mut server = dir
        .command()
        .args(args.iter().map(|v| v.as_str().unwrap()))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = server.stdin.take().unwrap();
    let mut lines = BufReader::new(server.stdout.take().unwrap()).lines();
    writeln!(input, "{}", json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}})).unwrap();
    assert!(lines.next().unwrap().unwrap().contains("serverInfo"));
    fs::write(dir.0.join("my test/pass-01.wav"), b"changed after startup").unwrap();
    writeln!(
        input,
        "{}",
        json!({"jsonrpc":"2.0","method":"notifications/initialized"})
    )
    .unwrap();
    writeln!(
        input,
        "{}",
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call",
        "params":{"name":"inspect_rig","arguments":{}}})
    )
    .unwrap();
    let answer: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
    assert_eq!(answer["result"]["structuredContent"]["audio"], report);
    assert_eq!(
        answer["result"]["structuredContent"]["source"],
        "synthetic_demo"
    );
    drop(input);
    assert!(server.wait().unwrap().success());
}
