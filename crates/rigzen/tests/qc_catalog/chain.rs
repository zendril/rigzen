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

/// The catalog here only has grid cells. It can draft parallel paths, but
/// cannot authorize a connected split without the registered lane models.
pub(super) fn parallel(
    dir: &std::path::Path,
    cli: &impl Fn(&[&str]) -> Value,
    tool: &mut impl FnMut(&str, Value, bool) -> Value,
) {
    assert_eq!(cli(&["models"])["routing"]["linked_parallel"], false);
    let mut d = tool("tone_status", json!({}), true)["definition"].clone();
    d["parallel"] = json!({"split":2,"merge":5});
    for at in ["R3C2", "R4C2", "R3C8"] {
        d["blocks"][at] = json!({"id":50123,"controls":{"Gain":2}});
    }
    let preview = tool("tone_preview", json!({"definition":d.to_string()}), true);
    assert_eq!(preview["routing_change"]["before"], "single_row");
    assert_eq!(preview["branch_a"], json!(["R3C2"]));
    assert_eq!(preview["branch_b"], json!(["R4C2"]));
    assert_eq!(preview["common_output"], json!(["R3C8"]));
    assert_eq!(preview["insertions"], 3);
    let apply = |tool: &mut dyn FnMut(&str, Value, bool) -> Value, p: &Value| {
        fs::write(dir.join("tone.yaml"), p["yaml"].as_str().unwrap()).unwrap();
        let id = p["preview_id"].as_str().unwrap();
        assert_eq!(
            cli(&["preview", "tone.yaml", "--session", "grid"])["preview_id"],
            id
        );
        let accepted = tool("tone_apply", json!({"preview_id":id}), true);
        assert_eq!(
            accepted,
            cli(&[
                "apply",
                "tone.yaml",
                "--simulate",
                "--session",
                "grid",
                "--approve",
                id
            ])
        );
    };
    apply(tool, &preview);
    let revision = tool(
        "tone_adjust",
        json!({"at":"R4C2","control":"Gain","value":3.5}),
        true,
    );
    assert_eq!(revision["change_count"], 1);
    assert_eq!(revision["changes"][0]["at"], "R4C2");
    apply(tool, &revision);
    let current = tool("tone_status", json!({}), true);
    assert_eq!(
        cli(&["models"])["verified_parallel_structural_operations"],
        json!([])
    );
    for edit in [
        json!({"operation":"move","at":"R4C2","to":"R4C4"}),
        json!({"operation":"replace","at":"R4C2","block":{"id":16005}}),
        json!({"operation":"remove","at":"R3C8"}),
    ] {
        let proposal = tool("tone_chain", edit.clone(), true);
        assert_eq!(
            proposal,
            cli(&["chain", "tone.yaml", "--edit", &edit.to_string()])
        );
        assert_eq!(proposal["verified_structural_operations"], json!([]));
        assert_eq!(proposal["routing"], "linked_parallel");
        assert_eq!(proposal["parallel"], d["parallel"]);
        assert_eq!(proposal["device_writes"], 0);
        assert_eq!(
            proposal["structural_changes"][0]["operation"],
            edit["operation"]
        );
    }
    tool(
        "tone_chain",
        json!({"operation":"remove","at":"R4C2"}),
        false,
    );
    assert_eq!(tool("tone_status", json!({}), true), current);
    let repeat = tool("tone_preview", json!({"definition":revision["yaml"]}), true);
    assert_eq!(repeat["change_count"], 0);
    assert_eq!(repeat["request_count"], 0);
    apply(tool, &repeat);
    let moved = tool(
        "tone_adjust",
        json!({"at":"R3.parallel","control":"merge","value":8}),
        true,
    );
    assert_eq!(moved["routing_change"]["previous_parallel"]["merge"], 5);
    assert_eq!(
        moved["changes"],
        json!([{"at":"R3.parallel","control":"merge","before":5,"after":8}])
    );
    assert_eq!(moved["branch_a"], json!(["R3C2", "R3C8"]));
    assert_eq!(moved["insertions"], 0);
    assert_eq!(
        moved["yaml"],
        cli(&[
            "adjust",
            "tone.yaml",
            "--at",
            "R3.parallel",
            "--control",
            "merge",
            "--value",
            "8"
        ])["yaml"]
    );
    apply(tool, &moved);
    let mut both = tool("tone_status", json!({}), true)["definition"].clone();
    both["parallel_r1"] = json!({"split":2,"merge":8});
    both["blocks"]["R2C3"] = json!({"id":50123});
    let dual = tool("tone_preview", json!({"definition":both.to_string()}), true);
    assert_eq!(dual["routing"], "linked_dual_parallel");
    assert_eq!(dual["stages"]["parallel_r1"]["branch_b"], json!(["R2C3"]));
    assert_eq!(dual["stages"]["parallel"]["branch_b"], json!(["R4C2"]));
    apply(tool, &dual);
    let repeat = tool("tone_preview", json!({"definition":dual["yaml"]}), true);
    assert!(repeat.get("routing_change").is_none());
    assert_eq!(repeat["request_count"], 0);
    apply(tool, &repeat);
    both["parallel_r1"]["split"] = 4.into();
    tool(
        "tone_preview",
        json!({"definition":both.to_string()}),
        false,
    );
}

#[test]
fn attached_routing_permission_requires_explicit_insert_and_catalog_permissions() {
    for missing in [
        "--catalog",
        "--allow-inserts",
        "--device",
        "--muted",
        "--approve",
        "--session",
    ] {
        let mut args = vec!["tone", "mcp", "--allow-routing"];
        for (flag, value) in [
            ("--catalog", "none"),
            ("--allow-inserts", ""),
            ("--device", ""),
            ("--muted", ""),
            ("--approve", "unused"),
            ("--session", "absent"),
        ] {
            if flag == missing {
                continue;
            }
            args.push(flag);
            if !value.is_empty() {
                args.push(value);
            }
        }
        let result = rigzen().args(&args).output().unwrap();
        assert_eq!(result.status.code(), Some(2), "{args:?}");
    }
}
