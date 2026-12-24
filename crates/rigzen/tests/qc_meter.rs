//! Synthetic meter takes only. Even a device-enabled MCP must start offline.
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Command, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

fn take(name: &str, peak: f64) -> Value {
    let absent = json!({"readings":0,"peak_db":null,"median_db":null});
    json!({
        "format":"rigzen.qc.meter","version":1,"firmware":"4.1.0","seconds":8,"position":0,
        "preset":name,"scene":"A","dirty":false,"frames":8,"status":"ok",
        "input_signal":true,"output_signal":true,
        "taps":{
            "input1":{"readings":8,"peak_db":-10.0,"median_db":-18.0},
            "grid12":{"readings":8,"peak_db":peak,"median_db":-12.0},
            "grid34":absent,"out12":absent,"out34":absent,"headphones":absent
        }
    })
}

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        Self::at(SystemTime::now())
    }

    fn at(now: SystemTime) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let stamp = now.duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rigzen-meter-{}-{stamp}-{sequence}",
            std::process::id()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn write(&self, name: &str, data: &Value) {
        fs::write(self.0.join(name), serde_json::to_vec(data).unwrap()).unwrap();
    }
    fn run(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_rigzen"));
        cmd.current_dir(&self.0).arg("qc-meter");
        cmd
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn meter_folders_are_independent_on_the_same_clock_tick() {
    let now = SystemTime::now();
    let first = Folder::at(now);
    let second = Folder::at(now);
    assert_ne!(first.0, second.0);
    first.write("take.json", &take("First", -9.0));
    assert!(!second.0.join("take.json").exists());
    drop(second);
    assert!(first.0.join("take.json").is_file());
}

#[test]
fn meter_rejects_bad_takes_and_options_before_device_access() {
    let folder = Folder::new();
    folder.write("take.json", &take("Reference", -9.0));
    let mut invalid = take("Invalid", -10.0);
    invalid["input_signal"] = false.into();
    folder.write("bad.json", &invalid);
    for args in [
        &["compare", "take.json", "bad.json"][..],
        &["mcp", "--reference", "bad.json"],
        &["mcp", "--seconds", "2"],
        &["mcp", "--device", "--seconds", "0"],
        &["read", "--seconds", "0"],
        &["read", "--seconds", "31"],
        &["read", "--out", "take.json"],
        &["read", "--out", "missing/take.json"],
    ] {
        let out = folder.run().args(args).output().unwrap();
        assert!(!out.status.success(), "{args:?}");
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(
            !error.contains("HID") && !error.contains("require Windows"),
            "{error}"
        );
    }
    assert_eq!(
        fs::read(folder.0.join("take.json")).unwrap(),
        serde_json::to_vec(&take("Reference", -9.0)).unwrap()
    );
}

#[test]
fn meter_cli_and_mcp_compare_the_same_frozen_takes() {
    let folder = Folder::new();
    folder.write("a.json", &take("First", -9.0));
    folder.write("b.json", &take("Second", -4.5));
    let out = folder
        .run()
        .args(["compare", "a.json", "b.json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let expected: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(expected["taps"]["grid12"]["peak_delta_db"], 4.5);
    assert_eq!(expected["input_peak_mismatch"], false);
    assert!(expected["taps"]["grid34"]["peak_delta_db"].is_null());
    for device in [false, true] {
        folder.write("b.json", &take("Second", -4.5));
        let mut cmd = folder.run();
        cmd.args(["mcp", "--reference", "a.json", "--candidate", "b.json"]);
        if device {
            cmd.args(["--device", "--seconds", "3"]);
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        let mut replies = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut ask = |msg: Value| -> Value {
            writeln!(input, "{msg}").unwrap();
            if msg.get("id").is_none() {
                return Value::Null;
            }
            let response: Value = serde_json::from_str(&replies.next().unwrap().unwrap()).unwrap();
            assert_eq!(response["id"], msg["id"]);
            response
        };
        let init = ask(
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"meter-test","version":"1"}}}),
        );
        assert!(init["result"]["serverInfo"].is_object());
        ask(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
        let tools = ask(json!({"jsonrpc":"2.0","method":"tools/list","id":2}));
        assert_eq!(
            tools["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["name"] == "qc_meter_read"),
            device
        );
        folder.write("b.json", &Value::Null);
        let mut call = |id: u8, name: &str, args: Value| {
            ask(
                json!({"id":id,"jsonrpc":"2.0","method":"tools/call","params":{"name":name,"arguments":args}}),
            )
        };
        let status = call(3, "qc_meter_status", json!({}));
        assert_eq!(
            status["result"]["structuredContent"]["live_seconds"],
            if device { json!(3) } else { Value::Null }
        );
        let report = call(4, "qc_meter_compare", json!({}));
        assert_eq!(report["result"]["structuredContent"], expected);
        for (id, name, args) in [
            (5, "qc_meter_compare", json!({"reference":"another.json"})),
            (6, "qc_meter_read", json!({"slot":"other","seconds":15})),
        ] {
            let error = call(id, name, args);
            assert!(error["error"].is_object() || error["result"]["isError"] == true);
        }
        drop(input);
        assert!(child.wait().unwrap().success());
    }
}
