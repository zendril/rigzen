//! Compare an H90 rehearsal replayed from disk with an independent in-memory assistant.
use super::*;

const PROGRAM: &str = r#"format: rigzen.h90
version: 1
name: Rehearsal
a:
  algorithm: Rotary
  controls: {Mix: 24, Tone: 8, Depth Mod: 15.25, Mod Source: Sine, Mod Rate: 0.125}
  assignments: {Horn Speed: {expression: [0, 1]}}
b:
  algorithm: Spring
  controls: {Mix: 35, Tension: 52}
  assignments: {Tremolo Intensity: {hot_switch: 2, end: 0.5}}
"#;

fn patch(a: &str, b: &str) -> String {
    format!(
        "format: rigzen.h90\nversion: 1\nmode: working\n\
         a: {{algorithm: Rotary, controls: {{{a}}}}}\n\
         b: {{algorithm: Spring, controls: {{{b}}}}}\n"
    )
}

struct Rehearsals<'a> {
    dir: &'a Path,
    call: &'a mut dyn FnMut(&str, Value) -> Value,
}

fn rehearse(name: &str, test: impl FnOnce(&mut Rehearsals<'_>)) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("h90-manual-{name}-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let (mut server, mut call) = assistant(&dir, &["--h90", "--simulate"]);
    let mut pair = Rehearsals {
        dir: &dir,
        call: &mut call,
    };
    let start = pair.preview(PROGRAM);
    pair.apply(&start, 0);
    test(&mut pair);
    drop(call);
    assert!(server.wait().unwrap().success());
    fs::remove_dir_all(dir).unwrap();
}

impl Rehearsals<'_> {
    fn log(&self) -> Vec<u8> {
        fs::read(self.dir.join("work/h90-rehearsal.jsonl")).unwrap()
    }

    fn compare(&mut self, cli: &mut Command, tool: &str, args: Value) -> Value {
        let result = report(cli.output().unwrap());
        assert_eq!(result, (self.call)(tool, args), "{tool}");
        assert_eq!(result["simulation"], true);
        assert_eq!(result["device_access"], false);
        assert_eq!(result["device_writes"], 0);
        assert_eq!(result["hardware_verified"], false);
        result
    }

    fn status(&mut self) -> Value {
        self.compare(
            tone(self.dir).args(["status", "--session", "work"]),
            "h90_status",
            json!({}),
        )
    }

    fn turn(&mut self, side: &str, control: &str, value: f64) -> Value {
        self.compare(
            tone(self.dir).args([
                "simulate-turn",
                "--session",
                "work",
                "--at",
                side,
                "--control",
                control,
                "--value",
                &value.to_string(),
            ]),
            "h90_simulate_turn",
            json!({"side":side, "control":control, "value":value}),
        )
    }

    fn command(&self, task: &str) -> Command {
        let mut cmd = tone(self.dir);
        cmd.args([task, "program.yaml", "--simulate", "--session", "work"]);
        cmd
    }

    fn preview(&mut self, yaml: &str) -> Value {
        fs::write(self.dir.join("program.yaml"), yaml).unwrap();
        self.compare(
            &mut self.command("preview"),
            "h90_preview",
            json!({"definition":yaml}),
        )
    }

    fn apply(&mut self, plan: &Value, edits: usize) -> Value {
        assert_eq!(plan["can_apply"], true, "{plan}");
        assert_eq!(plan["working_edits"], edits);
        let id = plan["preview_id"].as_str().unwrap();
        let result = self.compare(
            self.command("apply").args(["--approve", id]),
            "h90_apply",
            json!({"preview_id":id}),
        );
        assert_eq!(result["working_edits"], edits);
        assert_eq!(result["yaml"], plan["yaml"]);
        result
    }

    fn reapply(&mut self, state: &Value) {
        let log = self.log();
        let plan = self.preview(state["yaml"].as_str().unwrap());
        assert_eq!(plan["changes"], json!([]));
        let result = self.apply(&plan, 0);
        assert_eq!(result["revision"], state["revision"]);
        assert_eq!(self.status(), *state);
        assert_eq!(self.log(), log);
    }

    fn refused_apply(&mut self, plan: &Value, reason: &str, stale: bool) {
        let id = plan["preview_id"].as_str().unwrap();
        let mut cmd = self.command("apply");
        if stale {
            cmd.args(["--approve", id]);
        }
        let refused = cmd.output().unwrap();
        assert!(!refused.status.success());
        let message = String::from_utf8_lossy(&refused.stderr);
        assert!(message.contains(reason), "{message}");
        let denied = (self.call)("h90_apply", json!({"preview_id":id}));
        assert!(denied.get("error").is_some(), "{denied}");
    }

    fn reject(&mut self, yaml: &str, reason: &str) -> Value {
        let before = self.status();
        let log = self.log();
        let valid = self.preview(before["yaml"].as_str().unwrap());
        let blocked = self.preview(yaml);
        assert_eq!(self.preview(yaml), blocked);
        assert_eq!(blocked["can_apply"], false);
        assert_eq!(blocked["working_edits"], 0);
        assert!(blocked.get("preview_id").is_none());
        let blockers = blocked["blockers"].as_array().unwrap();
        assert_eq!(blockers.len(), 1);
        assert_eq!(blockers[0]["reason"], reason);
        // A blocked preview must also invalidate the previous MCP preview.
        self.refused_apply(&valid, reason, false);
        assert_eq!(self.status(), before);
        assert_eq!(self.log(), log);
        blocked
    }
}

fn proposal(status: &Value) -> &str {
    let suggestion = &status["manual_revision"];
    assert_eq!(suggestion["status"], "proposed");
    assert_eq!(suggestion["observation"], "simulation");
    assert_eq!(suggestion["request_count"], 0);
    assert_eq!(suggestion["device_access"], false);
    assert_eq!(suggestion["requires_fresh_preview"], true);
    assert_eq!(suggestion["approved"], false);
    assert_eq!(suggestion["applied"], false);
    suggestion["yaml"].as_str().unwrap()
}

#[test]
fn sparse_adoption_of_one_mix_preserves_the_other_through_an_unrelated_edit() {
    rehearse("sides", |pair| {
        let start = pair.status();
        pair.turn("A", "Mix", 28.);
        pair.turn("B", "Mix", 46.);
        let both = pair.turn("A", "Mix", 31.);
        assert_eq!(both["definition"], start["definition"]);
        assert_eq!(both["yaml"], start["yaml"]);
        assert_eq!(both["pending_manual_changes"].as_array().unwrap().len(), 2);
        assert_eq!(
            fs::read_to_string(pair.dir.join("program.yaml")).unwrap(),
            PROGRAM
        );
        pair.reapply(&both);

        let partial = pair.preview(&patch("Mix: 31", ""));
        let pending = json!([{"side":"B","key":"mmix","requested":35.,"working":46.}]);
        assert_eq!(partial["preserved"], pending);
        pair.apply(&partial, 0);
        let mut expected = start["definition"].clone();
        expected["a"]["controls"]["Mix"] = json!(31.);
        let held = pair.status();
        assert_eq!(held["definition"], expected);
        assert_eq!(held["working_sha256"], both["working_sha256"]);
        assert_eq!(held["pending_manual_changes"], pending);

        let revise = pair.preview(&patch("Tone: 12", ""));
        assert_eq!(revise["preserved"], pending);
        assert_eq!(revise["changes"][0]["control"], "Tone");
        pair.apply(&revise, 1);
        expected["a"]["controls"]["Tone"] = json!(12.);
        let revised = pair.status();
        assert_eq!(revised["definition"], expected);
        assert_eq!(revised["pending_manual_changes"], pending);
        assert_eq!(revised["working_sha256"], revise["projected_sha256"]);

        let full = pair.preview(proposal(&revised));
        assert_eq!(full["preserved"], json!([]));
        pair.apply(&full, 0);
        expected["b"]["controls"]["Mix"] = json!(46.);
        let done = pair.status();
        assert_eq!(done["definition"], expected);
        assert_eq!(done["native_sha256"], revised["working_sha256"]);
        assert_eq!(done["pending_manual_changes"], json!([]));
        assert!(done.get("manual_revision").is_none());
        pair.reapply(&done);
    });
}

#[test]
fn repeated_conflict_blocks_the_group_and_turning_back_clears_each_side_independently() {
    rehearse("conflict", |pair| {
        let start = pair.status();
        let original = pair.preview(&patch("Tone: 15", ""));
        assert_eq!(original["working_edits"], 1);
        let a = pair.turn("A", "Mix", 41.);
        pair.turn("B", "Mix", 47.);
        let blocked = pair.reject(&patch("Tone: 15", "Mix: 52"), "manual_conflict");
        assert_eq!(blocked["preserved"], a["pending_manual_changes"]);
        let conflict = &blocked["blockers"][0];
        assert_eq!(conflict["side"], "B");
        assert_eq!(conflict["control"], "Mix");
        assert_eq!(conflict["expected"], 35.);
        assert_eq!(conflict["from"], 47.);
        assert_eq!(conflict["to"], 52.);

        let left = pair.turn("B", "Mix", 35.);
        assert_eq!(left["pending_manual_changes"], a["pending_manual_changes"]);
        assert_eq!(left["working_sha256"], a["working_sha256"]);
        assert_eq!(proposal(&left), proposal(&a));
        let cleared = pair.turn("A", "Mix", 24.);
        assert_eq!(cleared["working_sha256"], start["working_sha256"]);
        assert_eq!(cleared["definition"], start["definition"]);
        assert_eq!(cleared["pending_manual_changes"], json!([]));
        assert!(cleared.get("manual_revision").is_none());

        // Identical settings after a round trip do not restore an old approval.
        let log = pair.log();
        let fresh = pair.preview(&patch("Tone: 15", ""));
        assert_eq!(fresh["definition_id"], original["definition_id"]);
        assert_ne!(fresh["preview_id"], original["preview_id"]);
        pair.refused_apply(&original, "stale", true);
        assert_eq!(pair.status(), cleared);
        assert_eq!(pair.log(), log);
        pair.reapply(&cleared);
    });
}

#[test]
fn replay_keeps_fractional_starting_limits_after_adopting_a_whole_number() {
    rehearse("fraction", |pair| {
        let fractional = pair.turn("A", "Depth Mod", 16.5);
        assert_eq!(pair.status(), fractional);
        assert_eq!(fractional["pending_manual_changes"][0]["working"], 16.5);
        let whole = pair.turn("A", "Depth Mod", 18.);
        assert_eq!(whole["pending_manual_changes"][0]["requested"], 15.25);
        let adoption = pair.preview(proposal(&whole));
        pair.apply(&adoption, 0);
        let accepted = pair.status();
        assert_eq!(accepted["definition"]["a"]["controls"]["Depth Mod"], 18.);
        assert_eq!(accepted["native_sha256"], whole["working_sha256"]);
        assert_eq!(accepted["pending_manual_changes"], json!([]));
        let blocked = pair.reject(
            &patch("Depth Mod: 20", "Tension: 57"),
            "requires_reversible_whole_number",
        );
        assert_eq!(blocked["blockers"][0]["control"], "Depth Mod");
        pair.reapply(&accepted);
    });
}
