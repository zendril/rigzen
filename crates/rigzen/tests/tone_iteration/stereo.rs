//! A stereo cabinet has two independent menus, even when labels match.
use super::*;

const LEFT: &str = "IR SELECTOR [1]";
const RIGHT: &str = "IR SELECTOR [9]";
const LEVEL: &str = "LEVEL [10] (dB)";
const MENU: [&str; 2] = ["--mic-map", "menu.json"];

fn write_menu(dir: &Path) {
    let models = report(tone(dir).args(["models", "32078"]).output().unwrap());
    let menu = json!({"format":"rigzen.mics","version":1,"firmware":"4.1.0",
    "cabinets":[{"id":32078,"model":models["models"][0]["model"],"selectors":{
        (LEFT):[{"key":"Synthetic_Left_A","label":"Near"}],
        (RIGHT):[{"key":"Synthetic_Right_A","label":"Near"},
                 {"key":"Synthetic_Right_B","label":"Far"}]
    }}]});
    fs::write(dir.join("menu.json"), menu.to_string()).unwrap();
}

fn verify_apply(dir: &Path, applied: &Value) {
    let cli = tone(dir)
        .args(["apply", "sound.yaml", "--simulate", "--session", "work"])
        .args(MENU)
        .output()
        .unwrap();
    assert_eq!(report(cli), *applied);
    assert_eq!(applied["device_access"], false);
    assert_eq!(applied["device_write_allowed"], false);
    assert_eq!(applied["unchanged_outside_plan"], true);
    assert_eq!(applied["saved"], false);
}

#[test]
fn stereo_mic_revisions_are_channel_specific_and_idempotent_in_cli_and_mcp() {
    let dir =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("tone-stereo-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    write_menu(&dir);
    let (mut server, mut call) = assistant(&dir, &MENU);
    let cli = |args: &[&str]| tone(&dir).args(args).args(MENU).output().unwrap();
    let models = report(cli(&["models", "32078"]));
    assert_eq!(call("tone_models", json!({"id":32078})), models);
    assert_eq!(models["device_access"], false);
    assert_eq!(models["device_write_allowed"], false);
    let fields = &models["models"][0]["controls"];
    for i in [1, 9] {
        let selector = &fields[i]["selector"];
        assert_eq!(selector["scope"], "shared");
        assert_eq!(selector["status"], "factory_menu");
        assert_eq!(selector["requires_catalog_default"], true);
        assert_eq!(selector["hardware_verified"], false);
        let level = &fields[i + 1]["working_level"];
        assert_eq!(level["requires_exact_preview"], true);
        assert_eq!(level["hardware_range_verified"], false);
    }
    assert_eq!(fields[10]["working_level"]["key"], LEVEL);

    let yaml = r#"format: rigzen.tone
version: 1
name: Stereo Example
blocks:
  R1C1:
    id: 32078
    controls:
      "IR SELECTOR [1]": {label: Near}
      "IR SELECTOR [9]": {label: Near}
      "LEVEL [10] (dB)": -4
"#;
    let file = dir.join("sound.yaml");
    fs::write(&file, yaml).unwrap();
    let check = report(cli(&["check", "sound.yaml"]));
    assert_eq!(check["valid"], true);
    assert_eq!(check["device_access"], false);
    let deps = check["microphone_dependencies"].as_array().unwrap();
    assert_eq!(deps.len(), 2);
    for (control, key) in [(LEFT, "Synthetic_Left_A"), (RIGHT, "Synthetic_Right_A")] {
        let mic = deps.iter().find(|m| m["control"] == control).unwrap();
        assert_eq!(mic["key"], key);
        assert_eq!(mic["hardware_verified"], false);
    }
    let missing = tone(&dir).args(["check", "sound.yaml"]).output().unwrap();
    assert!(!missing.status.success());
    // Conflicting options must fail during argument parsing.
    let mixed = cli(&["check", "sound.yaml", "--catalog", "menu.json"]);
    assert_eq!(mixed.status.code(), Some(2));

    let preview = call("tone_preview", json!({"definition":yaml}));
    let mut state = call("tone_apply", json!({"preview_id":preview["preview_id"]}));
    verify_apply(&dir, &state);
    let checkpoints = || fs::read_dir(dir.join("work")).unwrap().count();
    let original = call("tone_status", json!({}));
    let edit = |key: &str, value: &Value| {
        cli(&[
            "adjust",
            "sound.yaml",
            "--at",
            "R1C1",
            "--control",
            key,
            "--value",
            &value.to_string(),
        ])
    };
    for (key, value) in [
        (LEFT, json!({"label":"Far"})),
        (RIGHT, json!({"key":"Synthetic_Left_A"})),
        (LEVEL, json!("-4")),
    ] {
        assert!(!edit(key, &value).status.success(), "{key} {value}");
        let rejected = call(
            "tone_adjust",
            json!({"at":"R1C1","control":key,"value":value}),
        );
        assert!(rejected.get("error").is_some(), "{rejected}");
    }
    assert_eq!(call("tone_status", json!({})), original);
    assert_eq!(fs::read_to_string(&file).unwrap(), yaml);
    assert_eq!(checkpoints(), 1);

    // Restate the label by its exact key, then the same dB value as a decimal.
    for (key, value, requests, revision) in [
        (RIGHT, json!({"label":"Far"}), 1, 2),
        (RIGHT, json!({"key":"Synthetic_Right_B"}), 0, 2),
        (LEVEL, json!(-3), 1, 3),
        (LEVEL, json!(-3.0), 0, 3),
    ] {
        let before = fs::read(&file).unwrap();
        let revised = report(edit(key, &value));
        assert_eq!(fs::read(&file).unwrap(), before);
        let pending = call(
            "tone_adjust",
            json!({"at":"R1C1","control":key,"value":value}),
        );
        assert_eq!(revised["yaml"], pending["yaml"], "{key} {value}");
        fs::write(&file, revised["yaml"].as_str().unwrap()).unwrap();
        let next = call("tone_apply", json!({"preview_id":pending["preview_id"]}));
        verify_apply(&dir, &next);
        assert_eq!(next["insertions"], 0);
        assert_eq!(next["request_count"], requests);
        assert_eq!(next["revision"], revision);
        assert_eq!(checkpoints(), revision);
        if requests == 0 {
            assert_eq!(next["changes"], json!([]));
            assert_eq!(next["working_sha256"], state["working_sha256"]);
            assert_eq!(next["definition_id"], state["definition_id"]);
        } else {
            let changes = next["changes"].as_array().unwrap();
            assert_eq!(changes.len(), 1);
            assert_eq!(changes[0]["control"], key);
            assert_eq!(changes[0]["hardware_verified"], false);
            if key == LEVEL {
                assert_eq!(changes[0]["mic_preview_required"], true);
            }
            assert_ne!(next["working_sha256"], state["working_sha256"]);
        }
        state = next;
    }
    let status = report(
        tone(&dir)
            .args(["status", "--session", "work"])
            .output()
            .unwrap(),
    );
    assert_eq!(
        call("tone_status", json!({}))["definition"],
        status["definition"]
    );
    assert_eq!(
        status["definition"]["blocks"]["R1C1"]["controls"],
        json!({
            (LEFT):{"key":"Synthetic_Left_A"},(RIGHT):{"key":"Synthetic_Right_B"},(LEVEL):-3
        })
    );
    drop(call);
    assert!(server.wait().unwrap().success());
    fs::remove_dir_all(dir).unwrap();
}
