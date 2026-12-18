//! One conversational request should give one validated revision on either device.
use super::*;

const QC: &str = r#"format: rigzen.tone
version: 1
name: Example
blocks:
  R1C2: {id: 1139, controls: {GAIN: 3, TREBLE: 5}}
  R1C6: {id: 8012, controls: {"MIX (%)": 12}}"#;
const PEDAL: &str = r#"format: rigzen.h90
version: 1
name: Example
a:
  algorithm: Rotary
  controls: {Mix: 24, Mod Source: Sine, Mod Rate: 0.125, Tone: 8}
  assignments: {Horn Speed: {expression: [0, 1]}}
b:
  algorithm: Spring
  controls: {Mix: 35, Low Damping: 25, Tension: 52, Tremolo Intensity: 7}
  assignments: {Tremolo Intensity: {hot_switch: 2, end: 0.5}}
"#;

#[test]
fn simulated_h90_turns_survive_an_unrelated_revision_and_require_explicit_adoption() {
    let work = std::env::temp_dir().join(format!("rigzen-h90-manual-{}", std::process::id()));
    fs::create_dir(&work).unwrap();
    let path = work.join("program.yaml");
    fs::write(&path, PEDAL).unwrap();
    let run = |task| {
        cli(
            &work,
            &[task, "program.yaml", "--simulate", "--session", "desk"],
        )
    };
    let log = work.join("desk/h90-rehearsal.jsonl");
    let (mut child, mut send) = start_mcp(&work, &["--h90", "--simulate"]);
    send(
        "initialize",
        json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}),
    );
    send("notifications/initialized", json!({}));
    let mut call = |name: &str, args: Value| {
        send(
            "tools/call",
            json!({"name":format!("h90_{name}"),"arguments":args}),
        )["structuredContent"]
            .clone()
    };
    let base = call("preview", json!({"definition":PEDAL}));
    assert_eq!(
        call("apply", json!({"preview_id":base["preview_id"]})),
        run("apply")
    );
    let revise = json!({"side":"A","control":"Tone","value":26});
    let stale = call("adjust", revise.clone());
    let turn = || {
        cli(
            &work,
            &[
                "simulate-turn",
                "--session",
                "desk",
                "--at",
                "B",
                "--control",
                "Mix",
                "--value",
                "29",
            ],
        )
    };
    let manual = turn();
    assert_eq!(
        manual,
        call(
            "simulate_turn",
            json!({"side":"B","control":"Mix","value":29})
        )
    );
    assert_eq!(manual["definition"]["b"]["controls"]["Mix"], 35.);
    assert_eq!(manual["pending_manual_changes"][0]["side"], "B");
    assert_eq!(manual["manual_revision"]["observation"], "simulation");
    assert_eq!(manual["manual_revision"]["request_count"], 0);
    assert_eq!(manual["device_writes"], 0);
    let held = fs::read(&log).unwrap();
    assert_eq!(turn(), manual);
    assert_eq!(fs::read(&log).unwrap(), held);
    assert!(
        call("apply", json!({"preview_id":stale["preview_id"]}))
            .get("error")
            .is_some()
    );
    let conflict = call(
        "adjust",
        json!({"changes":[revise,{"side":"B","control":"Mix","value":32}]}),
    );
    assert_eq!(conflict["can_apply"], false);
    assert_eq!(conflict["blockers"][0]["reason"], "manual_conflict");
    assert_eq!(conflict["working_edits"], 0);
    assert_eq!(call("status", json!({})), manual);
    let plan = call("adjust", revise.clone());
    assert_eq!(plan["working_edits"], 1);
    assert_eq!(plan["preserved"][0]["working"], 29.);
    fs::write(&path, plan["yaml"].as_str().unwrap()).unwrap();
    assert_eq!(run("preview"), plan);
    assert!(
        !app()
            .current_dir(&work)
            .args([
                "apply",
                "program.yaml",
                "--simulate",
                "--session",
                "desk",
                "--approve",
                stale["preview_id"].as_str().unwrap()
            ])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(fs::read(&log).unwrap(), held);
    assert_eq!(
        run("apply"),
        call("apply", json!({"preview_id":plan["preview_id"]}))
    );
    let status = call("status", json!({}));
    assert_eq!(status, cli(&work, &["status", "--session", "desk"]));
    assert_eq!(status["working_sha256"], plan["projected_sha256"]);
    assert_ne!(plan["projected_sha256"], manual["working_sha256"]);
    let suggested = &status["manual_revision"]["yaml"];
    let accept = call("preview", json!({"definition":suggested}));
    assert_eq!(accept["working_edits"], 0);
    assert_eq!(accept["preserved"], json!([]));
    fs::write(&path, suggested.as_str().unwrap()).unwrap();
    assert_eq!(
        run("apply"),
        call("apply", json!({"preview_id":accept["preview_id"]}))
    );
    let adopted = call("status", json!({}));
    assert_eq!(adopted["working_sha256"], status["working_sha256"]);
    assert_eq!(adopted["pending_manual_changes"], json!([]));
    assert_eq!(adopted["definition"]["a"]["controls"]["Tone"], 26.);
    assert_eq!(adopted["definition"]["b"]["controls"]["Mix"], 29.);
    let done = fs::read(&log).unwrap();
    assert_eq!(run("apply")["working_edits"], 0);
    assert_eq!(fs::read(&log).unwrap(), done);
    drop(send);
    assert!(child.wait().unwrap().success());
    fs::remove_dir_all(work).unwrap();
}

#[test]
fn grouped_adjustments_have_one_preview_and_no_partial_acceptance() {
    let work = std::env::temp_dir().join(format!("rigzen-conversation-{}", std::process::id()));
    fs::create_dir(&work).unwrap();
    for (doc, mode, tools, amount) in [
        (QC, &[][..], "tone", "request_count"),
        (PEDAL, &["--h90", "--simulate"][..], "h90", "working_edits"),
    ] {
        let qc = tools == "tone";
        let file = "current.yaml";
        fs::write(work.join(file), doc).unwrap();
        let (mut child, mut send) = start_mcp(&work, mode);
        send(
            "initialize",
            json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}),
        );
        send("notifications/initialized", json!({}));
        let mut call = |action: &str, args: Value| {
            send(
                "tools/call",
                json!({"name":format!("{tools}_{action}"),"arguments":args}),
            )["structuredContent"]
                .clone()
        };
        let first = call("preview", json!({"definition":doc}));
        let initial = call("apply", json!({"preview_id":first["preview_id"]}));
        assert_eq!(initial["revision"], 1);
        let edits = if qc {
            json!([
                {"at":"R1C2","control":"GAIN","value":4},
                {"at":"R1C2","control":"TREBLE","value":4.5},
                {"at":"R1C6","control":"MIX (%)","value":12}
            ])
        } else {
            json!([
                {"side":"A","control":"Tone","value":35},
                {"side":"B","control":"mmix","value":27},
                {"side":"B","control":"Tension","value":52}
            ])
        };
        let preview = call("adjust", json!({"changes":edits}));
        assert_eq!(preview[amount], 2, "{preview}");
        let mut duplicate = edits.clone();
        duplicate[2] = edits[1].clone();
        if !qc {
            duplicate[2]["control"] = "Mix".into();
        }
        for invalid in [duplicate, json!([])] {
            assert!(
                call("adjust", json!({"changes":invalid}))
                    .get("error")
                    .is_some()
            );
        }
        assert!(
            call("apply", json!({"preview_id":preview["preview_id"]}))
                .get("error")
                .is_some()
        );
        assert_eq!(call("status", json!({}))["revision"], 1);
        if !qc {
            for at in ["program", "b.settings", "a.assignments"] {
                let protected = call("adjust", json!({"at":at,"control":"tails","value":true}));
                assert!(
                    protected["error"]
                        .as_str()
                        .unwrap()
                        .contains("standalone program")
                );
            }
            let blocked = call(
                "adjust",
                json!({"changes":[edits[0],{"side":"B","control":"Decay","value":2}]}),
            );
            assert_eq!(blocked["can_apply"], false);
            assert_eq!(blocked["working_edits"], 0);
            assert!(blocked.get("preview_id").is_none());
        }
        let mut list = edits.clone();
        if !qc {
            for c in list.as_array_mut().unwrap() {
                let side = c.as_object_mut().unwrap().remove("side").unwrap();
                c["at"] = side;
            }
        }
        let from_file = cli(&work, &["adjust", file, "--changes", &list.to_string()]);
        assert_eq!(from_file["yaml"], preview["yaml"]);
        assert_eq!(fs::read_to_string(work.join(file)).unwrap(), doc);
        let final_plan = call("adjust", json!({"changes":edits}));
        let result = call("apply", json!({"preview_id":final_plan["preview_id"]}));
        assert_eq!(result["revision"], 2);
        assert_eq!(result[amount], 2);
        assert_eq!(call("status", json!({}))["yaml"], from_file["yaml"]);
        assert_eq!(call("adjust", json!({"changes":edits}))[amount], 0);
        if qc {
            fs::write(work.join(file), from_file["yaml"].as_str().unwrap()).unwrap();
            let reset = cli(
                &work,
                &[
                    "adjust",
                    file,
                    "--at",
                    "R1C2",
                    "--control",
                    "GAIN",
                    "--inherit",
                ],
            );
            let plan = call(
                "adjust",
                json!({"at":"R1C2","control":"GAIN","value":{"inherit":true}}),
            );
            assert_eq!(plan["yaml"], reset["yaml"]);
            assert_eq!(plan["request_count"], 1);
        }
        drop(send);
        assert!(child.wait().unwrap().success());
    }
    fs::remove_dir_all(work).unwrap();
}
