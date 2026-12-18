//! Continue the same synthetic catalog and private simulation used by both
//! front ends. A chain edit must never be an implicit preview or approval.
use super::*;

pub(super) fn proposals(
    dir: &std::path::Path,
    cli: &impl Fn(&[&str]) -> Value,
    tool: &mut impl FnMut(&str, Value, bool) -> Value,
) {
    let original = fs::read_to_string(dir.join("tone.yaml")).unwrap();
    let status = tool("tone_status", json!({}), true);
    let revision = cli(&["status", "--session", "grid"]);
    let run = |edit: &str, extra: &[&str]| {
        rigzen()
            .current_dir(dir)
            .args([
                "tone",
                "chain",
                "tone.yaml",
                "--catalog",
                "one.json",
                "--edit",
                edit,
            ])
            .args(extra)
            .output()
            .unwrap()
    };
    for edit in [
        json!({"operation":"insert","at":"R1C3","block":{"id":50123,"controls":{"Gain":2}}}),
        json!({"operation":"replace","at":"R1C2","block":{"id":50123}}),
        json!({"operation":"remove","at":"R1C1"}),
        json!({"operation":"move","at":"R1C2","to":"R1C8"}),
    ] {
        let pending = tool(
            "tone_adjust",
            json!({"at":"R1C1","control":"Gain","value":4}),
            true,
        );
        let proposal = tool("tone_chain", edit.clone(), true);
        let command = cli(&["chain", "tone.yaml", "--edit", &edit.to_string()]);
        assert_eq!(proposal, command);
        assert_eq!(proposal["format"], "rigzen.tone.chain");
        assert_eq!(proposal["verified_structural_operations"], json!([]));
        assert_eq!(
            proposal["structural_changes"][0]["operation"],
            edit["operation"]
        );
        assert_eq!(proposal["requires_fresh_preview"], true);
        assert_eq!(proposal["device_access"], false);
        assert_eq!(proposal["device_writes"], 0);
        assert!(proposal.get("preview_id").is_none());
        let yaml = run(&edit.to_string(), &["--yaml"]);
        assert!(yaml.status.success());
        assert_eq!(String::from_utf8(yaml.stdout).unwrap(), proposal["yaml"]);
        tool(
            "tone_apply",
            json!({"preview_id":pending["preview_id"]}),
            false,
        );
        tool(
            "tone_apply",
            json!({"preview_id":proposal["definition_id"]}),
            false,
        );
        assert_eq!(tool("tone_status", json!({}), true), status);
    }
    for invalid in [
        json!({"operation":"move","at":"R1C1","to":"R1C2"}),
        json!({"operation":"remove","at":"R1C8"}),
        json!({"operation":"replace","at":"R1C1","block":{"id":50123}}),
        json!({"operation":"insert","at":"R1C3","block":{"id":50123,"controls":{"Gain":11}}}),
        json!({"operation":"remove","at":"R1C1","to":"R1C3"}),
    ] {
        let output = run(&invalid.to_string(), &[]);
        assert!(!output.status.success() && output.stdout.is_empty());
        tool("tone_chain", invalid, false);
    }
    let edit = json!({"operation":"move","at":"R1C2","to":"R1C8"});
    for extra in [
        &["--before", "missing"][..],
        &["--after", "missing"],
        &["--device"],
    ] {
        let bad = run(&edit.to_string(), extra);
        assert!(!bad.status.success() && bad.stdout.is_empty());
    }
    assert_eq!(tool("tone_status", json!({}), true), status);
    assert_eq!(cli(&["status", "--session", "grid"]), revision);
    assert_eq!(fs::read_to_string(dir.join("tone.yaml")).unwrap(), original);
    let moved = tool("tone_chain", edit, true);
    let plan = tool("tone_preview", json!({"definition":moved["yaml"]}), true);
    assert_eq!(plan["structural_changes"], moved["structural_changes"]);
    assert_eq!(tool("tone_status", json!({}), true), status);
    fs::write(dir.join("tone.yaml"), moved["yaml"].as_str().unwrap()).unwrap();
    assert_eq!(
        cli(&["preview", "tone.yaml", "--session", "grid"])["preview_id"],
        plan["preview_id"]
    );
    let approved = tool("tone_apply", json!({"preview_id":plan["preview_id"]}), true);
    let id = plan["preview_id"].as_str().unwrap();
    assert_eq!(
        approved,
        cli(&[
            "apply",
            "tone.yaml",
            "--simulate",
            "--approve",
            id,
            "--session",
            "grid"
        ])
    );
    let updated = tool("tone_status", json!({}), true);
    assert_eq!(
        updated["definition"]["blocks"]["R1C8"],
        status["definition"]["blocks"]["R1C2"]
    );
    assert!(updated["definition"]["blocks"].get("R1C2").is_none());
}
