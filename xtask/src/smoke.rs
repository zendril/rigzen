//! Rehearse a synthetic collection with a lone local executable and its read-only MCP.
use anyhow::{Context, Result, bail, ensure};
use rigzen_core::digest;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
use wait_timeout::ChildExt;

const INDEX: &str = "sample/collection.json";
const CHANGE: &str = r#"format: rigzen.variation
version: 1
qc:
  name: Afternoon
  blocks:
    R1C2:
      id: 46
      controls: {GAIN: {E: 4.5}}
h90:
  performance:
    A.diff.expression: {start: 0.75, end: 0.125}
    A.mmix.midi_cc: {cc: 21, start: 0.25, end: 0.5}
"#;

struct Standalone {
    work: tempfile::TempDir,
    exe: PathBuf,
}

impl Standalone {
    fn install(binary: &Path) -> Result<Self> {
        let work = tempfile::Builder::new()
            .prefix("rigzen standalone ")
            .tempdir()?;
        let exe = work
            .path()
            .join(binary.file_name().context("missing executable name")?);
        fs::copy(binary, &exe)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&exe, fs::Permissions::from_mode(0o755))?;
        }
        Ok(Self { work, exe })
    }

    // A second installation gets only the four files a player would check
    // out. No collection index, exports, journal or authoring session.
    fn recovery(&self) -> Result<()> {
        let fresh = Self::install(&self.exe)?;
        let layout = r#"format: rigzen.deployment
version: 1
devices:
  qc: {family: quad-cortex}
  h90: {family: h90, channel: 6, first_pc: 0}
programs:
  main-room: {source: sample/first.json, slot: 1}
  alternate: {source: sample/second.json, slot: 12}
presets:
  split:
    source: sample/qc.json
    setlist: Live
    position: 8
    on_load: {h90: main-room}
    scenes:
      F: {h90: alternate, selection: manual}
collections:
  show: [split]
protected:
  - {device: h90, slot: 99}
  - {device: qc, setlist: Live, position: 0}
"#;
        fs::write(fresh.file("rig.yaml"), layout)?;
        fs::create_dir(fresh.file("sample"))?;
        let sources = ["sample/qc.json", "sample/first.json", "sample/second.json"];
        for file in sources {
            fs::copy(self.file(file), fresh.file(file))?;
        }
        let report = fresh.cli(&["profiles", "acceptance", "rig.yaml"])?;
        let cases = &report["scenarios"];
        let stops = &cases["interruptions"];
        let qc = &stops["qc_construction"]["split"];
        ensure!(
            report["status"] == "simulation_passed"
                && report["device_writes"] == 0
                && report["full_device_restore_complete"] == false
                && report["musical_checks"]["measurements"].is_null()
                && report["preflight"]["relationships_verified"] == true
                && cases["empty_rig"]["simulated_saves"] == 3
                && cases["empty_rig"]["repeat_configuration_writes"] == 0
                && qc["after_block_insertion"].is_number()
                && qc["after_parameter_value"].is_number()
                && stops["recall"]["reverified"] == true
                && stops["final_verification"]["reverified"] == true,
            "standalone recovery failed"
        );
        for (device, count) in [("qc", 1), ("h90", 2)] {
            let replacement = &cases["replace"][device];
            let save = &stops["publication"][device];
            ensure!(
                replacement["simulated_saves"] == count
                    && replacement["preserved_sounds"] == 3 - count
                    && replacement["repeat_configuration_writes"] == 0
                    && save["absent_after_intent"] == "delivery_uncertain"
                    && save["lost_acknowledgement"] == "reconciled",
                "replacement or interruption check failed for {device}"
            );
        }
        let inventory = fresh.cli(&["inventory", "--deployment", "rig.yaml"])?;
        ensure!(
            inventory["deployment"]["review_sha256"] == report["preflight"]["review_sha256"]
                && inventory["totals"]["managed_sound"]["reopen"]["supported"] == 3
                && inventory["totals"]["managed_sound"]["replacement"]["unverified"] == 3,
            "recovery inventory differs from acceptance"
        );
        ensure!(
            fs::read_dir(fresh.work.path())?.count() == 3
                && fs::read_dir(fresh.file("sample"))?.count() == sources.len()
                && fs::read_to_string(fresh.file("rig.yaml"))? == layout,
            "recovery wrote an unexpected file"
        );
        for file in sources {
            ensure!(
                fs::read(self.file(file))? == fs::read(fresh.file(file))?,
                "recovery changed a source"
            );
        }
        Ok(())
    }

    fn file(&self, name: &str) -> PathBuf {
        self.work.path().join(name)
    }

    // A file for each stream avoids blocking on the pipe buffer for large replies.
    fn run(&self, args: &[&str], data: &[u8]) -> Result<Vec<u8>> {
        let mut input = tempfile::tempfile()?;
        input.write_all(data)?;
        input.rewind()?;
        let mut output = tempfile::tempfile()?;
        let mut child = Command::new(&self.exe)
            .current_dir(self.work.path())
            .args(args)
            .stdin(input)
            .stdout(output.try_clone()?)
            .spawn()?;
        let Some(status) = child.wait_timeout(Duration::from_secs(60))? else {
            let _ = child.kill();
            child.wait()?;
            bail!("standalone command timed out");
        };
        ensure!(status.success(), "standalone command failed: {args:?}");
        output.rewind()?;
        let mut bytes = Vec::new();
        output.read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    fn cli(&self, args: &[&str]) -> Result<Value> {
        Ok(serde_json::from_slice(&self.run(args, &[])?)?)
    }

    fn authoring(&self, compiled: &Value) -> Result<Value> {
        let coverage = self.cli(&["source", "capabilities", INDEX, "--collection", "--summary"])?;
        ensure!(
            coverage["device_write_allowed"] == false
                && coverage["h90"]["blocked_creations"] == json!([12])
                && coverage["qc"]["presets"]["split"]["blocked_h90_creations"]
                    == json!({"manual":12}),
            "unsupported manual creation route changed"
        );
        fs::write(
            self.file("scene.yaml"),
            "format: rigzen.variation\nversion: 1\nqc: {name: Solo, extract_scene: C}\n",
        )?;
        let extract = ["source", "vary", "sample/qc.json", "scene.yaml"];
        let scene = self.cli(&[&extract[..], &["--preview"]].concat())?;
        self.run(&[&extract[..], &["--out", "solo.yaml"]].concat(), &[])?;
        let single = &self.cli(&["source", "compile", "solo.yaml"])?["qc"];
        let orig = &compiled["qc"];
        let scenes = single["scenes"].as_object().context("missing scenes")?;
        ensure!(
            scene["result_sha256"]
                == self.cli(&["source", "check", "solo.yaml"])?["definition_sha256"]
                && single["rows"][0]["cells"][1]["bypass"] == json!({"shared":true})
                && single["rows"][2]["cells"][2]["model"]["parameters"][1]["values"]
                    == json!({"shared":true})
                && single["rows"][3]["cells"][3]["model"]["parameters"][1]["values"]
                    == json!({"shared":false})
                && !scenes.is_empty()
                && scenes.values().all(|s| s == &orig["scenes"]["C"])
                && single["midi"] == orig["midi"]
                && single["midi"]["on_load"]
                    .as_object()
                    .is_some_and(|v| !v.is_empty())
                && single["stomps"] == orig["stomps"],
            "scene extraction lost settings, assignments or PC zero"
        );
        self.run(
            &[
                "source",
                "compose",
                "--qc",
                "sample/qc.json",
                "--h90",
                "sample/first.json",
                "--manual-h90",
                "sample/second.json",
                "--on-load-slot",
                "1",
                "--channel",
                "6",
                "--first-pc",
                "0",
                "--manual-slot",
                "12",
                "--manual-scene",
                "F",
                "--out",
                "paired.yaml",
            ],
            &[],
        )?;
        ensure!(
            *compiled == self.cli(&["source", "compile", "paired.yaml"])?,
            "composition mismatch"
        );
        fs::write(self.file("change.yaml"), CHANGE)?;
        let vary = ["source", "vary", INDEX, "change.yaml", "--preset", "split"];
        let preview = self.cli(&[&vary[..], &["--preview"]].concat())?;
        self.run(&[&vary[..], &["--out", "afternoon.yaml"]].concat(), &[])?;
        ensure!(
            preview["pairings_preserved"] == true
                && preview["dependencies_preserved"] == true
                && preview["device_write_allowed"] == false
                && preview["yaml_sha256"] == digest(&fs::read(self.file("afternoon.yaml"))?),
            "variation preview differs from exported source"
        );
        let add = [
            "source",
            "add",
            INDEX,
            "afternoon.yaml",
            "--key",
            "late",
            "--on-load-slot",
            "2",
        ];
        let review = self.cli(&add)?;
        let id = review["review_id"].as_str().context("missing review")?;
        let result = self.cli(&[&add[..], &["--review-id", id, "--out", "library"]].concat())?;
        ensure!(
            result == self.cli(&[&add[..], &["--verify", "library"]].concat())?
                && result["file_readback_verified"] == true
                && result["programs"]["2"]["action"] == "add"
                && result["programs"]["12"]["action"] == "share"
                && result["pairings"]["program_change"] == 1
                && self.cli(&[
                    "source",
                    "collection",
                    "library/collection.json",
                    "--preset",
                    "split"
                ])? == *compiled,
            "adding a variation changed an original sound or role"
        );
        Ok(preview)
    }

    fn mcp(&self, expected: &Value, files: &Value, preview: &Value) -> Result<()> {
        let config = &self.cli(&["source", "mcp-config", INDEX, "--preset", "split"])?["mcpServers"]
            ["rigzen"];
        let cmd = config["command"]
            .as_str()
            .context("missing MCP executable")?;
        let args: Vec<String> = serde_json::from_value(config["args"].clone())?;
        ensure!(
            Path::new(cmd).canonicalize()? == self.exe.canonicalize()?
                && args.len() == 4
                && args[..2] == ["source", "mcp"]
                && Path::new(&args[2]).canonicalize()? == self.file(INDEX).canonicalize()?
                && args[3] == "--preset=split",
            "MCP configuration mismatch"
        );
        let requests = [
            json!({"id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"release-check","version":"1"}}}),
            json!({"method":"notifications/initialized"}),
            json!({"id":2,"method":"tools/list"}),
            json!({"id":3,"method":"tools/call","params":{"name":"inspect_rig","arguments":{"compact":true,"rehearse_installation":true,"isolate_source":true}}}),
            json!({"id":4,"method":"tools/call","params":{"name":"inspect_rig","arguments":{"variation_yaml":CHANGE}}}),
        ];
        let mut data = Vec::new();
        for mut msg in requests {
            msg["jsonrpc"] = "2.0".into();
            writeln!(data, "{msg}")?;
        }
        let output = self.run(&args.iter().map(String::as_str).collect::<Vec<_>>(), &data)?;
        let mut replies = BTreeMap::new();
        for line in std::str::from_utf8(&output)?.lines() {
            let mut v: Value = serde_json::from_str(line)?;
            let id = v["id"].as_u64().context("missing MCP reply ID")?;
            ensure!(
                (1..=4).contains(&id) && replies.insert(id, v["result"].take()).is_none(),
                "unexpected MCP reply"
            );
        }
        ensure!(
            replies.len() == 4 && replies[&1]["serverInfo"]["version"] == env!("CARGO_PKG_VERSION"),
            "invalid MCP session"
        );
        let tools = replies[&2]["tools"]
            .as_array()
            .context("missing MCP tools")?;
        ensure!(
            ["inspect_rig", "draft_recipe", "plan_changes"]
                .iter()
                .all(|&name| tools.iter().any(|t| t["name"] == name))
                && tools.iter().all(|tool| {
                    let a = &tool["annotations"];
                    a["readOnlyHint"] == true
                        && a["destructiveHint"] == false
                        && a["openWorldHint"] == false
                }),
            "unexpected MCP tools or permissions"
        );
        let source = &replies[&3]["structuredContent"]["source"];
        ensure!(
            replies[&3]["isError"] == false
                && source["installation"] == *expected
                && source["isolation"]["files"] == *files,
            "CLI and MCP reconstruction disagree"
        );
        ensure!(
            replies[&4]["isError"] == false && replies[&4]["structuredContent"] == *preview,
            "CLI and MCP variation previews disagree"
        );
        Ok(())
    }
}

fn rehearsal(report: &Value) -> Result<()> {
    ensure!(
        report["offline_only"] == true
            && report["device_access"] == false
            && report["hardware_ready"] == false,
        "expected an offline rehearsal"
    );
    let sim = &report["simulation"];
    ensure!(
        sim["complete"] == true
            && sim["initial_qc_presets"] == 0
            && sim["initial_h90_programs"] == 0
            && sim["qc_creates"] == 1
            && sim["h90_imports"] == 2
            && sim["hardware_acceptance_passed"] == false,
        "incomplete example installation"
    );
    let preset = &report["qc"]["split"];
    let path = &preset["signal_path"];
    let scenes: BTreeSet<String> = path["scenes"]
        .as_object()
        .context("missing QC scene trace")?
        .keys()
        .cloned()
        .collect();
    ensure!(
        preset["verified_after_all_creates"] == true
            && path["status"] == "traced"
            && scenes == ('A'..='H').map(|c| c.to_string()).collect()
            && ["branch_a", "branch_b"]
                .iter()
                .all(|&k| path[k].as_array().is_some_and(|v| !v.is_empty())),
        "incomplete QC trace"
    );
    let roles = &preset["pairings"];
    let (load, manual) = (&roles["on_preset_load"], &roles["manual"]);
    ensure!(
        roles["verified_on_device"] == false
            && load["program_change"] == 0
            && load["slot"] == 1
            && load["scene"] == "A"
            && manual["scene"] == "F"
            && manual["slot_before_manual_selection"] == 1
            && manual["selection"] == "manual"
            && manual["slot"] == 12
            && load["recalled_program_matches"] == true
            && manual["recalled_program_matches"] == true,
        "incorrect program pairing"
    );
    Ok(())
}

pub fn check(binary: &Path) -> Result<()> {
    let run = Standalone::install(binary)?;
    ensure!(
        std::str::from_utf8(&run.run(&["--version"], &[])?)?.trim()
            == concat!("rigzen ", env!("CARGO_PKG_VERSION")),
        "binary version mismatch"
    );
    ensure!(
        run.cli(&["compare", "A", "B", "--demo"])?["changes"]
            .as_array()
            .is_some_and(|a| a.len() == 1),
        "demo check failed"
    );
    let example = run.cli(&["source", "example", "--out", "sample"])?;
    let verify = || run.cli(&["source", "example", "--verify", "sample"]);
    ensure!(
        example == verify()?
            && example["file_readback_verified"] == true
            && example["files"].as_object().is_some_and(|a| a.len() == 4),
        "example source readback failed"
    );
    run.recovery()?;
    run.run(
        &["source", "yaml", "--example", "--out", "standalone.yaml"],
        &[],
    )?;
    let compiled = run.cli(&["source", "compile", "standalone.yaml"])?;
    ensure!(
        compiled == run.cli(&["source", "collection", INDEX, "--preset", "split"])?,
        "standalone YAML lost settings or a program role"
    );
    let sheets = run.cli(&["source", "yaml", INDEX, "--collection", "--out", "editable"])?;
    let plain = run.cli(&[
        "source",
        "compile",
        "editable/collection.json",
        "--collection",
        "--out",
        "compiled",
    ])?;
    ensure!(
        sheets["file_readback_verified"] == true
            && plain["file_readback_verified"] == true
            && plain["collection_sha256"] == sheets["original_collection_sha256"],
        "collection conversion failed"
    );
    let run_install = |action| {
        run.cli(&[
            "source",
            "install",
            "rehearse",
            INDEX,
            "--collection",
            action,
            "result",
        ])
    };
    let report = run_install("--out")?;
    ensure!(
        report == run_install("--verify")?,
        "rehearsal readback failed"
    );
    rehearsal(&report)?;
    let selected = run.cli(&["source", "install", "rehearse", INDEX, "--preset", "split"])?;
    let preview = run.authoring(&compiled)?;
    run.mcp(&selected, &example["files"], &preview)?;
    ensure!(example == verify()?, "example changed after inspection");
    println!("Verified standalone CLI, example, authoring, rehearsal, recovery and read-only MCP");
    Ok(())
}
