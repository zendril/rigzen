use super::*;

#[test]
fn offline_inventory_cli_and_mcp_share_coverage_filters_and_never_grant_access() {
    let root = std::env::temp_dir().join(format!("rigzen-inventory-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    fs::create_dir(root.join("book")).unwrap();
    fs::write(root.join("repo"), repository()).unwrap();
    let run = |args: &[&str]| rigzen().current_dir(&root).args(args).output().unwrap();
    assert!(
        run(&[
            "qc-catalog",
            "import",
            "--repo",
            "repo",
            "--firmware",
            "4.1.0",
            "--out",
            "book/catalog.json"
        ])
        .status
        .success()
    );
    fs::write(
        root.join("book/inputs.json"),
        br#"{"qc":{"catalog":"catalog.json"}}"#,
    )
    .unwrap();
    let inventory =
        |args: &[&str]| run(&[&["inventory", "--manifest", "book/inputs.json"][..], args].concat());
    let export = inventory(&["--out", "test.json", "--html", "same.html"]);
    assert!(
        export.status.success(),
        "{}",
        String::from_utf8_lossy(&export.stderr)
    );
    let summary: Value = serde_json::from_slice(&export.stdout).unwrap();
    assert_eq!(summary["qc"]["entries"], 2);
    assert_eq!(summary["qc"]["saved_examples"], 0);
    assert!(summary["kinds"].get("qc_save").is_none());
    assert_eq!(summary["qc"]["trials"], Value::Null);
    assert_eq!(summary["device_access"], false);
    assert_eq!(summary["device_write_allowed"], false);
    assert_eq!(summary["queue"]["qc_shared_bypass"], json!([]));
    assert!(!inventory(&["--out", "test.json"]).status.success());
    assert!(!inventory(&["--kind", "no_such_kind"]).status.success());
    assert!(
        !inventory(&["--stage", "recall", "--state", "good"])
            .status
            .success()
    );
    assert!(
        !inventory(&["--search", "unverified", "--html", "report.html"])
            .status
            .success()
    );
    assert!(inventory(&["--html", "report.html"]).status.success());
    assert_eq!(
        fs::read(root.join("same.html")).unwrap(),
        fs::read(root.join("report.html")).unwrap()
    );
    let report = fs::read_to_string(root.join("report.html")).unwrap();
    assert!(report.contains("rigzen.inventory") && !report.contains("__RIGZEN_DATA__"));
    let full: Value = serde_json::from_slice(&fs::read(root.join("test.json")).unwrap()).unwrap();
    assert_eq!(full["header"], summary);
    let page: Value = serde_json::from_slice(
        &inventory(&[
            "--search",
            "DeMo",
            "--stage",
            "recall",
            "--state",
            "unverified",
        ])
        .stdout,
    )
    .unwrap();
    assert!(page["matches"].as_u64().unwrap() > 0);
    assert!(!page.to_string().contains("catalog.json"));

    let mut child = rigzen()
        .current_dir(&root)
        .args(["inventory", "--catalog", "book/catalog.json", "--mcp"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut request = |msg: Value| -> Value {
        writeln!(input, "{msg}").unwrap();
        if msg["id"].is_null() {
            return Value::Null;
        }
        loop {
            let reply: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
            if reply["id"] == msg["id"] {
                return reply;
            }
        }
    };
    request(
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}),
    );
    request(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
    let mut call = |id: usize, name: &str, args: Value| {
        request(
            json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":args}}),
        )
    };
    assert_eq!(
        call(2, "inventory_summary", json!({}))["result"]["structuredContent"],
        summary
    );
    assert!(summary["kinds"].get("h90_assignment_binding").is_none());
    assert_eq!(
        call(
            3,
            "inventory_query",
            json!({"stage":"recall","state":"unverified","search":"DeMo"})
        )["result"]["structuredContent"],
        page
    );
    for (i, args) in [
        json!({"stage":"invented"}),
        json!({"catalog":"other"}),
        json!({"state":"partial"}),
        json!({"offset":99999}),
    ]
    .into_iter()
    .enumerate()
    {
        let bad = call(i + 4, "inventory_query", args);
        assert!(bad["result"]["isError"] == true || bad.get("error").is_some());
    }
    drop(input);
    assert!(child.wait().unwrap().success());
    fs::write(
        root.join("bad.json"),
        br#"{"qc":{"catalog":"book/catalog.json","evidence":["missing"]}}"#,
    )
    .unwrap();
    assert!(
        !run(&[
            "inventory",
            "--manifest",
            "bad.json",
            "--out",
            "bad-report.json"
        ])
        .status
        .success()
    );
    assert!(!root.join("bad-report.json").exists());
    // A matching summary or snapshot alone must never become an example.
    let dir = root.join("book/session");
    fs::create_dir_all(dir.join("finish")).unwrap();
    fs::write(dir.join("session.lock"), []).unwrap();
    fs::write(
        dir.join("catalog-start.json"),
        br#"{"position":2,"start_id":"demo"}"#,
    )
    .unwrap();
    fs::write(
        dir.join("finish/result.json"),
        br#"{"saved":true,"persisted_across_recall":true}"#,
    )
    .unwrap();
    for item in [
        json!({"session":"session"}),
        json!({"session":"session","evidence":[]}),
        json!({"session":"session","evidence":["missing"]}),
        json!({"session":"session","saved":true}),
    ] {
        fs::write(
            root.join("book/inputs.json"),
            serde_json::to_vec(&json!({"qc":{"catalog":"catalog.json","saves":[item]}})).unwrap(),
        )
        .unwrap();
        let rejected = inventory(&["--out", "bad-report.json"]);
        assert!(!rejected.status.success());
        assert!(rejected.stdout.is_empty());
        assert!(!root.join("bad-report.json").exists());
    }
    fs::remove_dir_all(root).unwrap();
}
