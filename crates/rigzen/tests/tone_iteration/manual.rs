//! The CLI reopens an on-disk simulation on every command. The MCP server
//! keeps an independent in-memory grid and receives only inline definitions.
use super::*;
use std::collections::BTreeMap;

const START: &str = r#"format: rigzen.tone
version: 1
name: Rehearsal
blocks:
  R1C2: {id: 1139, controls: {GAIN: 3.2, MASTER: 4}}
  R1C6: {id: 16005, controls: {"LEVEL (dB)": {A: -2, B: -4}}}
"#;

struct Sessions<'a> {
    dir: &'a Path,
    call: &'a mut dyn FnMut(&str, Value) -> Value,
}

fn rehearse(name: &str, test: impl FnOnce(&mut Sessions<'_>)) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("manual-{name}-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let (mut server, mut call) = assistant(&dir, &[]);
    let mut sessions = Sessions {
        dir: &dir,
        call: &mut call,
    };
    let start = sessions.preview(START);
    sessions.apply(&start);
    test(&mut sessions);
    drop(call);
    assert!(server.wait().unwrap().success());
    fs::remove_dir_all(dir).unwrap();
}

impl Sessions<'_> {
    fn journal(&self) -> BTreeMap<std::ffi::OsString, Vec<u8>> {
        fs::read_dir(self.dir.join("work"))
            .unwrap()
            .map(|entry| {
                let file = entry.unwrap();
                (file.file_name(), fs::read(file.path()).unwrap())
            })
            .collect()
    }

    fn status(&mut self) -> Value {
        let status = report(
            tone(self.dir)
                .args(["status", "--session", "work"])
                .output()
                .unwrap(),
        );
        assert_eq!(status, (self.call)("tone_status", json!({})));
        status
    }

    fn turn(&mut self, at: &str, key: &str, value: f64, scene: Option<&str>) -> Value {
        let mut cli = tone(self.dir);
        cli.args([
            "simulate-turn",
            "--session",
            "work",
            "--at",
            at,
            "--control",
            key,
            "--value",
            &value.to_string(),
        ]);
        let mut args = json!({"at":at,"control":key,"value":value});
        if let Some(scene) = scene {
            cli.args(["--scene", scene]);
            args["scene"] = scene.into();
        }
        let result = report(cli.output().unwrap());
        assert_eq!(result, (self.call)("tone_simulate_turn", args));
        assert_eq!(result["mode"], "simulation");
        assert_eq!(result["device_access"], false);
        assert_eq!(result["device_write_allowed"], false);
        let status = self.status();
        assert_eq!(status, result);
        status
    }

    fn command(&self, action: &str) -> Command {
        let mut cmd = tone(self.dir);
        cmd.args([action, "sound.yaml", "--session", "work", "--simulate"]);
        cmd
    }

    fn preview(&mut self, yaml: &str) -> Value {
        fs::write(self.dir.join("sound.yaml"), yaml).unwrap();
        self.preview_current()
    }

    fn preview_current(&mut self) -> Value {
        let yaml = fs::read_to_string(self.dir.join("sound.yaml")).unwrap();
        let preview = (self.call)("tone_preview", json!({"definition":yaml}));
        self.compare_preview(preview)
    }

    fn adjust(&mut self, at: &str, control: &str, value: i32) -> Value {
        let cli = report(
            tone(self.dir)
                .args([
                    "adjust",
                    "sound.yaml",
                    "--at",
                    at,
                    "--control",
                    control,
                    "--value",
                    &value.to_string(),
                ])
                .output()
                .unwrap(),
        );
        let preview = (self.call)(
            "tone_adjust",
            json!({"at":at,"control":control,"value":value}),
        );
        assert_eq!(cli["yaml"], preview["yaml"]);
        fs::write(self.dir.join("sound.yaml"), cli["yaml"].as_str().unwrap()).unwrap();
        self.compare_preview(preview)
    }

    fn compare_preview(&self, mut preview: Value) -> Value {
        assert!(
            preview.as_object_mut().unwrap().remove("yaml").is_some(),
            "{preview}"
        );
        assert_eq!(report(self.command("preview").output().unwrap()), preview);
        preview
    }

    fn apply(&mut self, preview: &Value) -> Value {
        assert_eq!(preview["can_apply"], true, "{preview}");
        let id = preview["preview_id"].as_str().unwrap();
        let result = report(
            self.command("apply")
                .args(["--approve", id])
                .output()
                .unwrap(),
        );
        assert_eq!(result, (self.call)("tone_apply", json!({"preview_id":id})));
        assert_eq!(result["device_access"], false);
        assert_eq!(result["device_write_allowed"], false);
        assert_eq!(result["saved"], false);
        assert_eq!(result["unchanged_outside_plan"], true);
        assert_eq!(result["working_sha256"], preview["projected_sha256"]);
        result
    }

    fn reapply(&mut self) {
        let before = self.status();
        let files = self.journal();
        let plan = self.preview_current();
        assert_eq!(plan["request_count"], 0);
        assert_eq!(plan["changes"], json!([]));
        let again = self.apply(&plan);
        assert_eq!(again["request_count"], 0);
        assert_eq!(again["working_sha256"], before["working_sha256"]);
        assert_eq!(self.status(), before);
        assert_eq!(self.journal(), files);
    }

    fn reject(&mut self, id: &Value, stale: bool) {
        let before = self.status();
        let files = self.journal();
        let mut apply = self.command("apply");
        if stale {
            apply.args(["--approve", id.as_str().unwrap()]);
        }
        let refused = apply.output().unwrap();
        assert!(!refused.status.success());
        let reason = if stale { "stale" } else { "conflict" };
        let message = String::from_utf8_lossy(&refused.stderr);
        assert!(message.contains(reason), "{message}");
        let denied = (self.call)("tone_apply", json!({"preview_id":id}));
        assert!(denied.get("error").is_some(), "{denied}");
        assert_eq!(self.status(), before);
        assert_eq!(self.journal(), files);
    }
}

fn proposal(status: &Value) -> &str {
    let proposal = &status["manual_revision"];
    assert_eq!(proposal["status"], "proposed", "{status}");
    assert_eq!(proposal["request_count"], 0);
    assert_eq!(proposal["observation"], "simulation");
    assert_eq!(proposal["requires_fresh_preview"], true);
    for field in ["applied", "approved", "device_access"] {
        assert_eq!(proposal[field], false, "{field}");
    }
    proposal["yaml"].as_str().unwrap()
}

#[test]
fn unrelated_edit_preserves_the_turn_until_explicit_zero_write_adoption() {
    rehearse("gain", |pair| {
        let initial = pair.status();
        let manual = pair.turn("R1C2", "GAIN", 4.1, None);
        assert_ne!(manual["working_sha256"], initial["working_sha256"]);
        assert_eq!(manual["definition"], initial["definition"]);
        assert_eq!(manual["yaml"], initial["yaml"]);
        assert_eq!(
            fs::read_to_string(pair.dir.join("sound.yaml")).unwrap(),
            START
        );
        assert_ne!(proposal(&manual), manual["yaml"].as_str().unwrap());

        // A change to another knob on the same amp must leave GAIN alone.
        let plan = pair.adjust("R1C2", "MASTER", 5);
        assert_eq!(plan["request_count"], 1);
        assert_eq!(plan["changes"][0]["control"], "MASTER");
        assert_eq!(plan["conflicts"], json!([]));
        let applied = pair.apply(&plan);
        assert_eq!(applied["insertions"], 0);
        assert_eq!(applied["request_count"], 1);
        let held = pair.status();
        let pending = held["pending_manual_changes"].as_array().unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0]["control"], "R1C2.GAIN");
        assert_eq!(pending[0]["working"].as_f64(), Some(4.1));
        let mut expected = initial["definition"].clone();
        expected["blocks"]["R1C2"]["controls"]["MASTER"] = 5.into();
        assert_eq!(held["definition"], expected);
        pair.reapply();

        let yaml = proposal(&held);
        let adoption = pair.preview(yaml);
        assert_eq!(adoption["request_count"], 0);
        assert_eq!(adoption["pending_manual_changes"], json!([]));
        assert_eq!(adoption["conflicts"], json!([]));
        assert_eq!(pair.status(), held);
        let accepted = pair.apply(&adoption);
        assert_eq!(accepted["request_count"], 0);
        assert_eq!(accepted["working_sha256"], held["working_sha256"]);
        let after = pair.status();
        expected["blocks"]["R1C2"]["controls"]["GAIN"] = json!(4.1);
        assert_eq!(after["definition"], expected);
        assert_eq!(after["pending_manual_changes"], json!([]));
        assert!(after.get("manual_revision").is_none());
        pair.reapply();
    });
}

#[test]
fn another_scene_turn_invalidates_a_preview_and_blocks_the_entire_conflicting_edit() {
    rehearse("scene", |pair| {
        let first = pair.turn("R1C6", "LEVEL (dB)", -5.25, Some("B"));
        let stale = pair.preview(proposal(&first));
        assert_eq!(stale["request_count"], 0);
        let moved = pair.turn("R1C6", "LEVEL (dB)", -6.25, Some("B"));
        assert_eq!(moved["definition"], first["definition"]);
        assert_ne!(moved["working_sha256"], first["working_sha256"]);
        pair.reject(&stale["preview_id"], true);

        // A is pending too. Only B conflicts, but MASTER must not be applied.
        let current = pair.turn("R1C6", "LEVEL (dB)", -3.5, Some("A"));
        assert_eq!(
            current["pending_manual_changes"].as_array().unwrap().len(),
            2
        );
        let mixed = START
            .replace("MASTER: 4", "MASTER: 5")
            .replace("B: -4", "B: -7");
        let plan = pair.preview(&mixed);
        assert_eq!(plan["can_apply"], false);
        assert_eq!(plan["request_count"], 0);
        assert_eq!(plan["changes"], json!([]));
        let conflicts = plan["conflicts"].as_array().unwrap();
        assert_eq!(conflicts.len(), 1);
        let conflict = &conflicts[0];
        assert_eq!(conflict["control"], "R1C6.LEVEL (dB).B");
        assert_eq!(
            plan["pending_manual_changes"][0]["control"],
            "R1C6.LEVEL (dB).A"
        );
        assert_eq!(conflict["previous"].as_f64(), Some(-4.));
        assert_eq!(conflict["working"].as_f64(), Some(-6.25));
        assert_eq!(conflict["requested"].as_f64(), Some(-7.));
        pair.reject(&plan["preview_id"], false);
        assert_eq!(pair.status(), current);

        let latest = proposal(&current);
        let adoption = pair.preview(latest);
        assert_eq!(adoption["request_count"], 0);
        let accepted = pair.apply(&adoption);
        assert_eq!(accepted["working_sha256"], current["working_sha256"]);
        let mut expected = current["definition"].clone();
        expected["blocks"]["R1C6"]["controls"]["LEVEL (dB)"] = json!({"A":-3.5,"B":-6.25});
        let after = pair.status();
        assert_eq!(after["definition"], expected);
        assert_eq!(after["pending_manual_changes"], json!([]));
        pair.reapply();
    });
}
