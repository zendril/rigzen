//! A complete synthetic grid encoded independently of the source compiler.
use super::{
    Fixture, get,
    qc::{bytes, value},
    save,
};
use serde_json::json;
use std::fs;

fn block(model: u32, scene: bool) -> Vec<u8> {
    let mut model_bytes = value(1, model);
    if model == 0 {
        for n in 6..=8 {
            model_bytes.extend(value(n, 0));
        }
    } else {
        let mut p = value(4, u32::from(scene));
        for _ in 0..8 {
            let mut raw = vec![0x15];
            raw.extend(0.5_f32.to_le_bytes());
            p.extend(bytes(5, &raw));
        }
        model_bytes.extend(bytes(2, &p));
    }
    model_bytes
}

fn complete_grid() -> Vec<u8> {
    grid_with_bypass(false)
}

fn grid_with_bypass(assigned: bool) -> Vec<u8> {
    fixture_grid(assigned, b"Example", false)
}

fn fixture_grid(assigned: bool, name: &[u8], full: bool) -> Vec<u8> {
    let blank = name.is_empty();
    let model_bytes = |id, scene| {
        // Empty-grid lane and tempo controls have a full, unassigned
        // expression range on every parameter, including the first.
        let mut b = if blank && id != 0 {
            value(1, id)
        } else {
            block(id, scene)
        };
        if full && id != 0 {
            let count = match id {
                16005 => 4,
                23000 | 28000 => 5,
                25000 => 24,
                _ => 1,
            };
            for _ in usize::from(!blank)..count {
                let mut p = value(1, 0);
                for (tag, bound) in [(0x15, 0_f32), (0x1d, 1.)] {
                    p.push(tag);
                    p.extend(bound.to_le_bytes());
                }
                p.extend(value(4, 0));
                p.extend(bytes(5, &[0x15, 0, 0, 0, 0]).repeat(8));
                b.extend(bytes(2, &p));
            }
        }
        b
    };
    let mut g = bytes(2, name);
    g.extend(bytes(9, b"private-test-id"));
    for key in [0x2d, 0x35] {
        g.push(key);
        g.extend(0.5_f32.to_le_bytes());
    }
    g.extend(value(7, 0));
    for scene in b'A'..=b'H' {
        g.extend(bytes(15, &[scene]));
    }
    g.extend(bytes(31, &[5; 8]));
    for row in 0..4 {
        let mut lane = value(1, if blank { 0 } else { row });
        lane.extend(value(2, if blank { 0 } else { row + 1 }));
        let mut bypass = vec![];
        for column in 0..8 {
            let used = !blank && (row, column) == (1, 2);
            lane.extend(bytes(5, &model_bytes(if used { 16005 } else { 0 }, used)));
            let mut flags = bytes(1, &[]).repeat(8);
            if used {
                flags.extend(value(3, u32::from(assigned)));
            }
            bypass.extend(bytes(1, &flags));
        }
        lane.extend(bytes(9, &model_bytes(23000, false)));
        lane.extend(bytes(13, &model_bytes(28000, false)));
        g.extend(bytes(11, &lane));
        g.extend(bytes(18, &bypass));
    }
    for (field, count) in [(16, 12), (17, 10), (33, 120)] {
        g.extend(bytes(field, &[]).repeat(count));
    }
    g.extend(bytes(
        19,
        &model_bytes(if full { 25000 } else { 88888 }, false),
    ));
    for field in [20, 21, 29, 30] {
        g.extend(bytes(field, &[1]));
    }
    for field in 22..=24 {
        g.extend(bytes(field, if blank { b"4.1.0" } else { b"4.0.0" }));
    }
    g.extend(value(36, 0));
    g.extend(value(37, 0));
    g
}

#[test]
fn qc_select_from_vacant_reviews_two_reads_and_replays_a_single_switch_offline() {
    use super::{digest, manifest};
    let f = Fixture::empty();
    let grid = fixture_grid(false, b"", true);
    let mut listing = [bytes(1, b"test-key"), bytes(3, b"Test")].concat();
    listing.extend(bytes(
        7,
        &[bytes(1, b"hidden-key"), bytes(3, b"Example")].concat(),
    ));
    listing.extend(bytes(7, &[]).repeat(255));
    let archive = |folder: &str, t: u64, position: u8, dirty: bool| {
        let path = f.0.join(folder);
        fs::create_dir(&path).unwrap();
        save(
            &path.join("report.json"),
            json!({
                "source":"qc_vacant_working_grid","firmware":"4.1.0","position":position,
                "active_scene":"A","dirty":dirty,"directory_record_blank":true,
                "occupied_working_cells":0,"nonempty_midi_records":0,"stomp_mappings":0,
                "has_working_title":false,"saved_preset_identity":false,"clean_blank_proven":false,
                "write_allowed":false,"binding":{"device":digest(b"unit"),"observed_us":t,
                "position":position,"active_scene":0,"dirty":dirty},
                "setlist_sha256":digest(br#"["qc-setlist-v1","test-key"]"#),
                "directory_sha256":digest(&listing),"catalog_sha256":digest(b"opaque"),
                "working_sha256":digest(&grid)
            }),
        );
        fs::write(path.join("working.pb"), &grid).unwrap();
        fs::write(path.join("setlist.pb"), &listing).unwrap();
        fs::write(path.join("model-repo.bin"), b"opaque").unwrap();
        manifest(&path, "qc_vacant");
    };
    archive("first", 1, 7, false);
    archive("second", 2, 7, false);
    archive("dirty", 3, 7, true);
    let select = [
        "qc-select",
        "--from-vacant",
        "--before",
        "first",
        "--check",
        "second",
        "--position",
    ];
    let vacant = [&select[..], &["8", "--vacant"]].concat();
    let preview = f.ok(&vacant);
    let review: serde_json::Value = serde_json::from_str(&preview).unwrap();
    let id = review["selection_id"].as_str().unwrap();
    assert_eq!(review["review"]["source"], 7);
    assert_eq!(review["review"]["position"], 8);
    assert_eq!(review["review"]["sends_save"], false);
    assert_eq!(review["review"]["automatic_return"], false);
    assert_eq!(review["review"]["muted_required"], true);
    let named = f.json(&[&select[..], &["0", "--expect-name", "Example"]].concat());
    assert_ne!(named["selection_id"], id);
    assert!(!named.to_string().contains("hidden-key"));
    f.fail(
        &[&select[..], &["0", "--expect-name", "example"]].concat(),
        "exact name",
    );
    f.fail(
        &[&select[..], &["7", "--vacant"]].concat(),
        "already on requested",
    );
    let mut wrong = vacant.clone();
    wrong.remove(1);
    f.fail(&wrong, "expected a QC capture");
    let mut dirty = vacant.clone();
    dirty[5] = "dirty";
    f.fail(&dirty, "clean, empty");
    f.fail(
        &[
            &vacant[..],
            &["--selection-id", id, "--execute", "--out", "run"],
        ]
        .concat(),
        "requires --muted",
    );
    f.fail(
        &[
            &vacant[..],
            &[
                "--selection-id",
                "stale",
                "--execute",
                "--muted",
                "--out",
                "run",
            ],
        ]
        .concat(),
        "selection ID mismatch",
    );
    let run = f.0.join("run");
    fs::create_dir(&run).unwrap();
    archive("run/before", 3, 7, false);
    archive("run/after", 4, 8, false);
    fs::write(run.join("selection.json"), preview.trim_end()).unwrap();
    let verify = [&vacant[..], &["--selection-id", id, "--verify", "run"]].concat();
    fs::write(run.join("intent.json"), b"{}").unwrap();
    f.fail(&verify, "review or intent mismatch");
    fs::write(
        run.join("intent.json"),
        br#"{"delivery":"unknown","automatic_retry":false}"#,
    )
    .unwrap();
    let result = f.json(&verify);
    assert_eq!(result["position_verified"], true);
    assert_eq!(result["saved_bytes_verified"], false);
    assert_eq!(result["all_directory_records_unchanged"], 256);
}

#[test]
fn generated_example_rebuilds_from_four_checked_members_without_any_device_input() {
    let f = Fixture::empty();
    let preview = f.json(&["source", "example"]);
    assert_eq!(preview["synthetic"], true);
    assert_eq!(preview["file_readback_verified"], false);
    assert_eq!(preview["files"].as_object().unwrap().len(), 4);
    assert_eq!(fs::read_dir(&f.0).unwrap().count(), 0);
    let create = ["source", "example", "--out", "demo"];
    let verify = ["source", "example", "--verify", "demo"];
    let made = f.json(&create);
    assert_eq!(made["file_readback_verified"], true);
    assert_eq!(made["output_sha256"], preview["output_sha256"]);
    assert_eq!(made, f.json(&verify));
    f.fail(&create, "new candidate directory");
    let index = "demo/collection.json";
    let sim = |mode| {
        f.json(&[
            "source",
            "install",
            "rehearse",
            index,
            "--collection",
            mode,
            "built",
        ])
    };
    let report = sim("--out");
    assert_eq!(report, sim("--verify"));
    assert_eq!(report["simulation"]["complete"], true);
    assert_eq!(report["simulation"]["qc_creates"], 1);
    assert_eq!(report["simulation"]["h90_imports"], 2);
    assert_eq!(report["simulation"]["hardware_acceptance_passed"], false);
    assert_eq!(report["h90"]["import_order"], json!([1, 12]));
    let qc = &report["qc"]["split"];
    assert_eq!(qc["verified_after_all_creates"], true);
    let path = &qc["signal_path"];
    assert_eq!(path["status"], "traced");
    assert_eq!(path["branch_a"], json!(["R3C3"]));
    assert_eq!(path["branch_b"], json!(["R4C4"]));
    let scenes = &path["scenes"];
    assert_eq!(scenes.as_object().unwrap().len(), 8);
    assert_eq!(scenes["A"]["bypassed"], json!(["R1C2"]));
    assert_eq!(scenes["F"]["bypassed"], json!([]));
    assert_eq!(
        scenes["A"]["assigned_controls"]["R4C4.param[1]"]["value"],
        false
    );
    assert_eq!(
        scenes["F"]["assigned_controls"]["R4C4.param[1]"]["value"],
        true
    );
    let roles = &qc["pairings"];
    assert_eq!(roles["on_preset_load"]["program_change"], 0);
    assert_eq!(roles["on_preset_load"]["slot"], 1);
    assert_eq!(roles["manual"]["scene"], "F");
    assert_eq!(roles["manual"]["slot_before_manual_selection"], 1);
    assert_eq!(roles["manual"]["slot"], 12);
    assert_eq!(roles["verified_on_device"], false);
    f.ok(&[
        "source",
        "recipe",
        index,
        "--preset",
        "split",
        "--move-stomp",
        "2",
        "5",
        "--out",
        "move.json",
    ]);
    let plan = f.json(&["source", "plan", index, "--preset", "split", "move.json"]);
    assert_eq!(plan["changes"], 1);
    let member = f.0.join("demo/second.json");
    fs::write(&member, b"{}").unwrap();
    f.fail(&verify, "differs from reconstruction");
    assert_eq!(fs::read(&member).unwrap(), b"{}");
    fs::remove_file(member).unwrap();
    f.fail(&verify, "missing file");
}

#[test]
fn source_capabilities_distinguish_writers_defaults_and_profile_evidence() {
    let f = Fixture::empty();
    f.json(&["source", "example", "--out", "sample"]);
    f.ok(&["source", "yaml", "--example", "--out", "rig.yaml"]);
    let index = "sample/collection.json";
    let report = f.json(&["source", "capabilities", "rig.yaml"]);
    assert_eq!(
        report,
        f.json(&["source", "capabilities", index, "--preset", "split"])
    );
    assert_eq!(report["source_rebuilt"], true);
    assert_eq!(report["device_write_allowed"], false);
    assert_eq!(report["physical_verification_of_this_source"], false);
    let q = &report["qc"];
    assert_eq!(q["midi"]["build"], "single_on_load_pc");
    assert_eq!(q["midi"]["active_messages"], 1);
    assert_eq!(report["pairings"]["program_change"], 0);
    assert_eq!(q["route"]["profile"], "linked_parallel");
    let pedal = &q["models"]["R1C2"];
    assert_eq!(pedal["bypass"]["windows_readback"], true);
    assert_eq!(pedal["controls"][3]["build"], "match_default");
    assert_eq!(pedal["controls"][3]["source_edit"], false);
    assert_eq!(
        pedal["controls"][3]["reason"],
        "selector_requires_observed_default"
    );
    assert_eq!(
        pedal["protected_by_reason"]["selector_requires_observed_default"]["match_default"],
        json!([3])
    );
    assert_eq!(pedal["controls"][0]["build"], "sparse");
    let bright = &q["models"]["R3C3"]["controls"][1];
    assert_eq!(bright["source_edit"], true);
    assert_eq!(bright["scope"], "scenes");
    assert_eq!(bright["windows_assignment_readback"], true);
    assert_eq!(bright["windows_value_readback"], false);
    let first = &report["h90"];
    assert_eq!(first["creation_encoder"], true);
    assert_eq!(first["windows_creation_readback_for_layout"], true);
    assert_eq!(
        first["sides"]["A"]["assignments"][0]["source_edit_fields"],
        json!(["normalized_end"])
    );
    let second = &report["manual_h90"];
    assert_eq!(second["creation_encoder"], false);
    assert_eq!(second["source_routing_edit"], true);
    assert_eq!(second["control_count"], 10);
    assert_eq!(
        second["sides"]["A"]["assignments"][2]["source_edit_fields"],
        json!([])
    );
    let brief = f.json(&["source", "capabilities", index, "--collection", "--compact"]);
    let preset = &brief["presets"]["split"];
    assert_eq!(preset["counts"], q["counts"]);
    assert!(preset["models"]["R1C2"].get("controls").is_none());
    assert_eq!(brief["programs"]["12"]["users"][0]["role"], "manual");
    assert_eq!(brief["programs"]["1"]["users"][0]["role"], "on_preset_load");
    assert_eq!(
        brief["programs"]["1"]["control_count"],
        first["control_count"]
    );
    assert_eq!(brief["programs"]["12"]["creation_encoder"], false);
    let one = f.json(&["source", "capabilities", "sample/first.json"]);
    assert!(one.get("qc").is_none());
    assert_eq!(one["h90"], report["h90"]);
    f.fail(
        &[
            "source",
            "capabilities",
            index,
            "--preset",
            "split",
            "--collection",
        ],
        "cannot be used",
    );
}

#[test]
fn coverage_groups_shared_roles_and_keeps_prior_evidence_separate() {
    let f = Fixture::empty();
    f.json(&["source", "example", "--out", "sample"]);
    let index = "sample/collection.json";
    let path = f.0.join(index);
    let mut lib = get(&path);
    fs::copy(f.0.join("sample/qc.json"), f.0.join("sample/other.json")).unwrap();
    lib["presets"]["split.alt"] = json!({"file":"other.json","on_load_slot":1});
    save(&path, lib.clone());
    let args = ["source", "capabilities", index, "--collection", "--summary"];
    let result = f.json(&args);
    assert_eq!(result["format"], "rigzen.collection-coverage");
    for field in [
        "device_write_allowed",
        "factory_defaults_verified",
        "hardware_ready",
        "physical_verification_of_this_source",
    ] {
        assert_eq!(result[field], false);
    }
    let q = &result["qc"];
    let h = &result["h90"];
    assert_eq!(q["count"], 2);
    assert_eq!(h["count"], 2);
    assert_eq!(h["controls"], 20);
    assert_eq!(h["blocked_creations"], json!([12]));
    assert_eq!(h["programs"]["1"]["users"].as_array().unwrap().len(), 2);
    assert_eq!(
        q["presets"]["split"]["blocked_h90_creations"],
        json!({"manual":12})
    );
    assert_eq!(
        q["presets"]["split.alt"]["blocked_h90_creations"],
        json!({})
    );
    assert_eq!(q["presets"]["split.alt"]["pairings"]["program_change"], 0);
    assert_eq!(
        q["grid_models"]["46"]["positions"]["split.alt"],
        json!(["R1C2"])
    );
    assert!(
        q["presets"]["split"]["stomp_blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s.as_str().unwrap().ends_with(".custom_label"))
    );
    let protection = q["grid_protection"].as_object().unwrap();
    let occurrences = protection
        .values()
        .map(|v| v["occurrences"].as_u64().unwrap())
        .sum::<u64>();
    assert_eq!(
        occurrences,
        q["grid_controls"]["protected"].as_u64().unwrap()
    );
    let selectors = &protection["selector_requires_observed_default"];
    assert_eq!(selectors["model_controls"]["46"], json!([3]));
    assert!(selectors["by_build"]["match_default"].as_u64().unwrap() >= 2);
    let grid = q["grid_controls"]["controls"].as_u64().unwrap();
    let lanes = q["lane_and_tempo_controls"]["controls"].as_u64().unwrap();
    assert!(grid > 0 && lanes > 0);
    assert_eq!(
        grid + lanes,
        2 * q["presets"]["split"]["all_controls"]["controls"]
            .as_u64()
            .unwrap()
    );
    assert_eq!(
        grid,
        2 * q["presets"]["split"]["grid"]["controls"].as_u64().unwrap()
    );
    lib["presets"] = json!({});
    save(&path, lib);
    let only = f.json(&args);
    assert_eq!(only["qc"]["count"], 0);
    assert_eq!(only["qc"]["with_source_blockers"], json!([]));
    assert_eq!(only["h90"]["programs"]["1"]["users"], json!([]));
    assert_eq!(only["h90"]["blocked_creations"], h["blocked_creations"]);
    f.fail(
        &["source", "capabilities", index, "--summary"],
        "--collection",
    );
    f.fail(
        &[
            "source",
            "capabilities",
            index,
            "--summary",
            "--compact",
            "--collection",
        ],
        "cannot be used",
    );
}

#[test]
fn addition_protects_shared_programs_and_only_remaps_the_new_rig() {
    let f = Fixture::empty();
    let index = "original/collection.json";
    f.json(&["source", "example", "--out", "original"]);
    f.ok(&["source", "yaml", "--example", "--out", "rig.yaml"]);
    let before = f.json(&["source", "collection", index, "--preset", "split"]);
    let request = ["source", "add", index, "rig.yaml", "--key", "Split"];
    let shared = f.json(&request);
    assert_eq!(shared["programs"]["1"]["action"], "share");
    assert_eq!(shared["programs"]["12"]["action"], "share");
    assert_eq!(shared["pairings"]["program_change"], 0);
    assert_eq!(shared["added_members"], json!(["qc-Split.yaml"]));
    assert_eq!(shared["physical_slot_checked"], false);
    f.fail(
        &["source", "add", index, "rig.yaml", "--key", "split"],
        "already in use",
    );
    fs::write(f.0.join("settings.yaml"),"format: rigzen.variation\nversion: 1\nqc: {name: Evening}\nh90: {name: One}\nmanual_h90: {name: Two}\n").unwrap();
    f.ok(&[
        "source",
        "vary",
        "rig.yaml",
        "settings.yaml",
        "--out",
        "new.yaml",
    ]);
    let fork = ["source", "add", index, "new.yaml", "--key", "night"];
    f.fail(&fork, "different H90 program at logical slot 1 ");
    let primary = [&fork[..], &["--on-load-slot", "3"]].concat();
    f.fail(&primary, "different H90 program at logical slot 12 ");
    f.fail(
        &[&primary[..], &["--manual-slot", "3"]].concat(),
        "overlapping",
    );
    let args = [&primary[..], &["--manual-slot", "4"]].concat();
    let preview = f.json(&args);
    assert_eq!(preview["preserved_members"], 3);
    assert_eq!(preview["programs"]["3"]["action"], "add");
    assert_eq!(preview["programs"]["4"]["users"][0]["scene"], "F");
    assert_eq!(preview["original_pairings"]["program_change"], 0);
    assert_eq!(preview["pairings"]["program_change"], 2);
    assert_eq!(preview["device_write_allowed"], false);
    let review = preview["review_id"].as_str().unwrap();
    let write = [&args[..], &["--review-id", review, "--out", "set"]].concat();
    let created = f.json(&write);
    assert_eq!(created["file_readback_verified"], true);
    assert_eq!(created, f.json(&[&args[..], &["--verify", "set"]].concat()));
    f.fail(&write, "new candidate directory");
    for name in ["first.json", "second.json", "qc.json"] {
        assert_eq!(
            fs::read(f.0.join("set").join(name)).unwrap(),
            fs::read(f.0.join("original").join(name)).unwrap()
        );
    }
    assert_eq!(
        f.json(&[
            "source",
            "collection",
            "set/collection.json",
            "--preset",
            "split"
        ]),
        before
    );
    let mut expected = f.json(&["source", "compile", "new.yaml"]);
    let actual = f.json(&[
        "source",
        "collection",
        "set/collection.json",
        "--preset",
        "night",
    ]);
    expected["qc"]["midi"]["on_load"]["0"]["param3"] = json!(2);
    expected["pairings"]["program_change"] = json!(2);
    expected["pairings"]["manual"]["slot"] = json!(4);
    expected["pairings"]["on_preset_load"]["slot"] = json!(3);
    expected["protected_sha256"] = actual["protected_sha256"].clone();
    assert_eq!(actual, expected);
    fs::write(f.0.join("set/extra.yaml"), "other").unwrap();
    f.fail(
        &[&args[..], &["--verify", "set"]].concat(),
        "unexpected file",
    );
    let original = f.0.join("original/first.json");
    let mut raw = fs::read(&original).unwrap();
    raw.push(b' ');
    fs::write(original, raw).unwrap();
    f.fail(
        &[&args[..], &["--review-id", review, "--out", "stale"]].concat(),
        "differs from the reviewed inputs",
    );
    assert!(!f.0.join("stale").exists());
}

#[test]
fn addition_supports_program_only_and_never_treats_pc_zero_as_empty() {
    let f = Fixture::empty();
    let index = "sample/collection.json";
    f.json(&["source", "example", "--out", "sample"]);
    f.fail(
        &["source", "add", index, "sample/qc.json", "--key", "plain"],
        "require empty MIDI",
    );
    f.fail(
        &["source", "add", index, "sample/first.json", "--slot", "1"],
        "already declared",
    );
    f.fail(
        &["source", "add", index, "sample/first.json", "--slot", "0"],
        "invalid or overlapping",
    );
    let add = ["source", "add", index, "sample/first.json", "--slot", "7"];
    let out = f.json(&[&add[..], &["--out", "more"]].concat());
    assert_eq!(out["programs"]["7"]["users"], json!([]));
    let check = f.json(&["source", "collection", "more/collection.json"]);
    assert_eq!(
        check["programs"]["7"]["definition_sha256"],
        check["programs"]["1"]["definition_sha256"]
    );
    let qc = f.0.join("bare.pb");
    fs::write(qc, complete_grid()).unwrap();
    f.ok(&["source", "draft", "--qc", "bare.pb", "--out", "bare.json"]);
    let isolated = f.json(&[
        "source",
        "add",
        index,
        "bare.json",
        "--key",
        "../../no-path",
        "--out",
        "extra",
    ]);
    let name = isolated["added_members"][0].as_str().unwrap();
    assert!(name.starts_with("qc-") && name.ends_with(".yaml") && !name.contains('/'));
    assert_eq!(isolated["programs"], json!({}));
    assert_eq!(
        f.json(&[
            "source",
            "collection",
            "extra/collection.json",
            "--preset",
            "../../no-path"
        ]),
        get(&f.0.join("bare.json"))
    );
}

#[test]
fn arrangement_preserves_both_roles_and_refuses_a_novel_or_stale_grid() {
    let f = Fixture::empty();
    f.json(&["source", "example", "--out", "lib"]);
    let index = "lib/collection.json";
    let mut catalog = get(&f.0.join(index));
    catalog["presets"]["other"] = json!({"file":"other.yaml","on_load_slot":1});
    save(&f.0.join(index), catalog);
    let first = f.0.join("lib/qc.json");
    let untouched = fs::read(&first).unwrap();
    fs::write(f.0.join("donor.yaml"), "format: rigzen.variation\nversion: 1\nqc:\n  name: Donor\n  blocks:\n    R3C3:\n      id: 1181\n      controls: {\"OUTPUT (dB)\": -8.5}\n").unwrap();
    f.ok(&[
        "source",
        "vary",
        "lib/qc.json",
        "donor.yaml",
        "--out",
        "lib/other.yaml",
    ]);
    let original = f.json(&["source", "collection", index, "--preset", "split"]);
    let donor = f.json(&["source", "compile", "lib/other.yaml"]);
    let y = r#"format: rigzen.arrangement
version: 1
name: New edition
base: split
blocks:
  R3C3:
    replace: 1181
    copy: {preset: other, cell: R3C3, id: 1181}
"#;
    let req = f.0.join("layout.yaml");
    fs::write(&req, y).unwrap();
    let action = ["source", "arrange", index, "layout.yaml"];
    let preview = [&action[..], &["--preview"]].concat();
    let result = f.json(&preview);
    assert_eq!(result["placement"]["can_compile"], true);
    assert_eq!(result["h90_programs_preserved"], true);
    assert_eq!(result["diff"]["mapping_match"], true);
    let write = [&action[..], &["--out", "built.yaml"]].concat();
    f.ok(&write);
    f.fail(&write, "without overwriting");
    assert_eq!(fs::read(first).unwrap(), untouched);
    let next = f.json(&["source", "compile", "built.yaml"]);
    let mut expected = original;
    expected["qc"]["name"] = json!("New edition");
    expected["qc"]["rows"][2]["cells"][2] = donor["qc"]["rows"][2]["cells"][2].clone();
    expected["protected_sha256"] = next["protected_sha256"].clone();
    assert_eq!(next, expected);
    fs::write(
        &req,
        y.replace("base: split", "base: split\ncollection_sha256: wrong"),
    )
    .unwrap();
    f.fail(&preview, "different collection");
    fs::write(&req, y.replace("R3C3:\n    replace: 1181", "R1C5:")).unwrap();
    let blocked = f.json(&preview);
    assert_eq!(blocked["placement"]["can_compile"], false);
    f.fail(
        &[&action[..], &["--out", "unbound.yaml"]].concat(),
        "--preview",
    );
    assert!(!f.0.join("unbound.yaml").exists());
    fs::write(req, y.replace("cell: R3C3", "file: other.yaml")).unwrap();
    f.fail(&preview, "invalid change document");
}

#[test]
fn compose_separate_members_matches_a_collection_and_keeps_the_manual_role_off_midi() {
    let f = Fixture::empty();
    f.json(&["source", "example", "--out", "original"]);
    let i = "original/collection.json";
    let assembled = f.json(&["source", "collection", i, "--preset", "split"]);
    f.ok(&[
        "source",
        "yaml",
        "original/first.json",
        "--out",
        "primary.yaml",
    ]);
    let args = [
        "source",
        "compose",
        "--qc",
        "original/qc.json",
        "--h90",
        "primary.yaml",
        "--channel",
        "6",
        "--first-pc",
        "0",
        "--on-load-slot",
        "1",
    ];
    let pair = [
        "--manual-h90",
        "original/second.json",
        "--manual-slot",
        "12",
        "--manual-scene",
        "F",
    ];
    let out = ["--out", "pair.yaml"];
    let compose = [&args[..], &pair, &out].concat();
    f.ok(&compose);
    f.fail(&compose, "without overwriting");
    assert_eq!(f.json(&["source", "compile", "pair.yaml"]), assembled);
    let mut other = args;
    *other.last_mut().unwrap() = "9";
    f.fail(&other, "preset-load PC");
    f.ok(&[&other[..], &["--set-on-load", "--out", "one.yaml"]].concat());
    let one = f.json(&["source", "compile", "one.yaml"]);
    assert!(one["manual_h90"].is_null() && one["pairings"]["manual"].is_null());
    assert_eq!(one["h90"], assembled["h90"]);
    let mut expected = assembled["qc"].clone();
    expected["midi"]["on_load"]["0"]["param3"] = json!(8);
    assert_eq!(one["qc"], expected);
    f.fail(
        &[&args[..], &["--manual-h90", "original/second.json"]].concat(),
        "--manual-scene",
    );
    let mut mixed = args;
    mixed[3] = "pair.yaml";
    f.fail(&mixed, "standalone QC");
    mixed[3] = "original/qc.json";
    mixed[5] = "pair.yaml";
    f.fail(&mixed, "standalone H90");
    fs::remove_file(f.0.join("primary.yaml")).unwrap();
    for file in ["collection.json", "first.json", "second.json", "qc.json"] {
        fs::remove_file(f.0.join("original").join(file)).unwrap();
    }
    assert_eq!(f.json(&["source", "compile", "pair.yaml"]), assembled);
}

#[test]
fn yaml_collection_round_trip_edits_and_portable_filename_collisions() {
    let f = Fixture::empty();
    f.ok(&["source", "yaml", "--example", "--out", "split.yaml"]);
    f.json(&["source", "example", "--out", "original"]);
    let original = "original/collection.json";
    let as_yaml = [
        "source",
        "yaml",
        original,
        "--collection",
        "--out",
        "sheets",
    ];
    let result = f.json(&as_yaml);
    assert_eq!(result["file_readback_verified"], true);
    assert_eq!(result["definition_count"], 3);
    assert_eq!(result["native_candidates_identical"], true);
    f.fail(&as_yaml, "new candidate directory");
    f.fail(&["source", "yaml", original, "--collection"], "--out");
    let sheets = "sheets/collection.json";
    let assembled = f.json(&["source", "collection", sheets, "--preset", "split"]);
    assert_eq!(assembled, f.json(&["source", "compile", "split.yaml"]));
    assert_eq!(
        assembled,
        f.json(&["source", "collection", original, "--preset", "split"])
    );
    let checked = f.json(&[
        "source",
        "compile",
        sheets,
        "--collection",
        "--out",
        "plain",
    ]);
    assert_eq!(
        checked["collection_sha256"],
        result["original_collection_sha256"]
    );
    assert_eq!(checked["member_format"], "json");
    assert_eq!(
        f.json(&["source", "collection", "plain/collection.json"]),
        f.json(&["source", "collection", original])
    );
    let args = ["--preset", "split"];
    f.ok(&[
        &["source", "recipe", sheets][..],
        &args,
        &["--move-stomp", "2", "5", "--out", "edit.json"],
    ]
    .concat());
    let plan = f.json(&["source", "plan", sheets, "--preset", "split", "edit.json"]);
    let applied = f.json(&[
        "source",
        "apply",
        sheets,
        "--preset",
        "split",
        "edit.json",
        "--plan-id",
        plan["plan_id"].as_str().unwrap(),
        "--out",
        "revised",
    ]);
    assert_eq!(
        applied["collection_revision"]["changed_files"],
        json!(["qc.yaml"])
    );
    assert!(
        fs::read_to_string(f.0.join("revised/qc.yaml"))
            .unwrap()
            .starts_with("format: rigzen.rig")
    );
    assert_eq!(
        fs::read(f.0.join("sheets/first.yaml")).unwrap(),
        fs::read(f.0.join("revised/first.yaml")).unwrap()
    );
    assert_ne!(
        f.json(&[
            "source",
            "collection",
            "revised/collection.json",
            "--preset",
            "split"
        ]),
        assembled
    );
    let mut index = get(&f.0.join(original));
    index["presets"]["split"]["file"] = json!("FIRST.yaml");
    fs::copy(f.0.join("sheets/qc.yaml"), f.0.join("original/FIRST.yaml")).unwrap();
    save(&f.0.join("original/mixed.json"), index);
    f.fail(
        &[
            "source",
            "yaml",
            "original/mixed.json",
            "--collection",
            "--out",
            "ambiguous",
        ],
        "collision",
    );
    assert!(!f.0.join("ambiguous").exists());
    fs::copy(f.0.join("sheets/qc.yaml"), f.0.join("original/qc.json")).unwrap();
    f.fail(&["source", "collection", original], "expected JSON");
}

#[test]
fn installed_qc_receipt_is_reproducible_and_requires_the_same_complete_source() {
    let f = Fixture::empty();
    fs::write(f.0.join("input.pb"), fixture_grid(true, b"Sample", true)).unwrap();
    f.ok(&["source", "draft", "--qc", "input.pb", "--out", "sound.json"]);
    fs::remove_file(f.0.join("input.pb")).unwrap();
    let common = [
        "source",
        "install",
        "rehearse",
        "sound.json",
        "--qc-position",
        "255",
    ];
    let run = |args: &[&str]| f.json(&[&common[..], args].concat());
    let receipt = run(&["--out", "run"]);
    assert_eq!(receipt["hardware_ready"], false);
    assert_eq!(receipt["qc"]["preset"]["scene_bypass_values"], 8);
    assert_eq!(
        receipt["qc"]["preset"]["native_scalar_request_roundtrips"],
        8
    );
    assert_eq!(receipt["qc"]["preset"]["storage"]["position"], 255);
    assert_eq!(receipt, run(&["--verify", "run"]));
    f.fail(
        &[&common[..], &["--out", "run"]].concat(),
        "new candidate directory",
    );
    f.fail(
        &[&common[..], &["--coros", "4.2.0"]].concat(),
        "unsupported_coros",
    );
    fs::write(f.0.join("run/qc-255-operations.json"), b"[]").unwrap();
    f.fail(
        &[&common[..], &["--verify", "run"]].concat(),
        "differs from reconstruction",
    );
}

#[test]
fn source_mcp_rehearsal_matches_cli_after_startup_file_is_removed() {
    use std::{
        io::{BufRead, BufReader, Write},
        process::{Command, Stdio},
    };
    let f = Fixture::empty();
    let mut grid = fixture_grid(true, b"Sample", true);
    grid.extend(bytes(
        27,
        &[value(1, 1), value(2, 2), value(3, 3), value(4, 0)].concat(),
    ));
    fs::write(f.0.join("input.pb"), grid).unwrap();
    f.ok(&["source", "draft", "--qc", "input.pb", "--out", "sound.json"]);
    fs::remove_file(f.0.join("input.pb")).unwrap();
    let args = ["source", "recipe", "sound.json", "--move-stomp", "3", "0"];
    let draft = f.json(&args);
    assert_eq!(draft["group"]["assignments"][0]["address"], "R2C3");
    assert!(draft["group"]["momentary"].is_null());
    f.fail(
        &[&args[..], &["--block", "R2C3"]].concat(),
        "cannot be used",
    );
    save(&f.0.join("move.json"), draft.clone());
    let review = f.json(&["source", "plan", "sound.json", "move.json"]);
    assert_eq!(review["reverse_grid_match"], true);
    let id = review["plan_id"].as_str().unwrap();
    let result = f.json(&[
        "source",
        "apply",
        "sound.json",
        "move.json",
        "--plan-id",
        id,
        "--out",
        "revised.json",
    ]);
    assert_eq!(result["file_readback_verified"], true);
    let changed = get(&f.0.join("revised.json"));
    assert_eq!(changed["qc"]["stomps"]["assignments"][0]["stomp_index"], 0);
    let mut expected = get(&f.0.join("sound.json"));
    expected["qc"]["stomps"]["assignments"][0]["stomp_index"] = json!(0);
    expected["protected_sha256"] = changed["protected_sha256"].clone();
    assert_eq!(changed, expected);
    for path in ["move.json", "revised.json"] {
        fs::remove_file(f.0.join(path)).unwrap();
    }
    f.ok(&["source", "yaml", "sound.json", "--out", "sound.yaml"]);
    let sheet = fs::read_to_string(f.0.join("sound.yaml")).unwrap();
    fs::remove_file(f.0.join("sound.yaml")).unwrap();
    let cli = f.json(&["source", "install", "rehearse", "sound.json"]);
    let readiness = f.json(&["source", "install", "readiness", "sound.json"]);
    let compact = f.json(&["source", "capabilities", "sound.json", "--compact"]);
    let variation = "format: rigzen.variation\nversion: 1\nqc:\n  name: Fresh\n";
    fs::write(f.0.join("variation.yaml"), variation).unwrap();
    let vary = ["source", "vary", "sound.json", "variation.yaml"];
    let preview = f.json(&[&vary[..], &["--preview"]].concat());
    let new = f.ok(&vary);
    fs::remove_file(f.0.join("variation.yaml")).unwrap();
    assert_eq!(readiness["summary"]["qc_install_blocked"], 1);
    let mut child = Command::new(env!("CARGO_BIN_EXE_rigzen"))
        .current_dir(&f.0)
        .args(["source", "mcp", "sound.json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    writeln!(input,"{}",json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}})).unwrap();
    assert!(lines.next().unwrap().unwrap().contains("protocolVersion"));
    fs::remove_file(f.0.join("sound.json")).unwrap();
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
        "params":{"name":"inspect_rig","arguments":{"compact":true,"rehearse_installation":true}}})
    )
    .unwrap();
    let response: serde_json::Value =
        serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
    let mut call = |id: u32, name: &str, arguments: serde_json::Value| {
        writeln!(input,"{}",json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":arguments}})).unwrap();
        serde_json::from_str::<serde_json::Value>(&lines.next().unwrap().unwrap()).unwrap()["result"].clone()
    };
    assert_eq!(
        call(11, "inspect_rig", json!({"variation_yaml":variation}))["structuredContent"],
        preview
    );
    let varied = call(
        12,
        "inspect_rig",
        json!({"variation_yaml":variation,"rig_yaml":true}),
    );
    assert_eq!(
        varied["structuredContent"]["yaml"].as_str().unwrap().trim(),
        new.trim()
    );
    assert_eq!(
        call(
            13,
            "inspect_rig",
            json!({"variation_yaml":variation,"compact":true})
        )["isError"],
        true
    );
    assert_eq!(
        call(
            14,
            "inspect_rig",
            json!({"variation_yaml":"path: file.yaml"})
        )["isError"],
        true
    );
    let proposal = call(3, "draft_recipe", json!({"move_stomp":[3,0]}));
    let recipe = &proposal["structuredContent"]["recipe"];
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(recipe.as_str().unwrap()).unwrap(),
        draft
    );
    assert_eq!(
        call(4, "plan_changes", json!({"recipe":recipe}))["structuredContent"],
        review
    );
    assert_eq!(
        call(
            5,
            "draft_recipe",
            json!({"move_stomp":[3,0],"scene_states":true})
        )["isError"],
        true
    );
    let exported = call(6, "inspect_rig", json!({"rig_yaml":true}));
    assert_eq!(exported["structuredContent"]["yaml"], sheet);
    assert_eq!(
        call(
            8,
            "inspect_rig",
            json!({"capabilities":true,"compact":true})
        )["structuredContent"],
        compact
    );
    assert_eq!(
        call(
            9,
            "inspect_rig",
            json!({"capabilities":true,"rig_yaml":true})
        )["isError"],
        true
    );
    assert_eq!(exported["structuredContent"]["device_write_allowed"], false);
    assert_eq!(
        call(7, "inspect_rig", json!({"rig_yaml":true,"compact":true}))["isError"],
        true
    );
    drop(input);
    assert!(child.wait().unwrap().success());
    assert_eq!(
        response["result"]["structuredContent"]["source"]["readiness"],
        readiness
    );
    assert_eq!(
        response["result"]["structuredContent"]["source"]["installation"],
        cli
    );
    assert_eq!(fs::read_dir(&f.0).unwrap().count(), 0);
}

#[test]
fn offline_qc_staging_guards_preservation_and_never_certifies_saved_bytes() {
    let f = Fixture::empty();
    let capture = |folder: &str, t: u64, selected: usize, created: bool, drift: bool| {
        let path = f.0.join(folder);
        super::qc_at(&path, selected as u32, 0, 0);
        let name = if selected == 6 {
            "New Voice"
        } else {
            "Example"
        };
        let grid = fixture_grid(true, name.as_bytes(), true);
        let mut q = super::parse_binary(&grid).unwrap();
        q.firmware = Some("4.1.0".into());
        q.active_scene = Some('A');
        let mut report = get(&path.join("report.json"));
        report["qc"] = json!(q);
        let s = &mut report["session"];
        s["dirty"] = json!(false);
        for (i, title) in [(4, "Example"), (6, "New Voice")] {
            if i == 4 || created {
                s["directory"]["slots"][i]["name"] = json!(title);
                s["directory"]["slots"][i]["has_key"] = json!(true);
            }
        }
        let mut records = (0_u32..256)
            .map(|n| super::digest(&n.to_le_bytes()))
            .collect::<Vec<_>>();
        if created {
            records[6] = super::digest(b"new entry");
        }
        if drift {
            records[13] = super::digest(b"unrelated");
        }
        s["binding"] = json!({"observed_us":t,"device":super::digest(b"device"),"setlist":super::digest(b"setlist"),
            "preset":super::digest(&(selected as u64).to_le_bytes()),"records":records,
            "directory":super::digest(&[u8::from(created)]),"blank_records":if created{vec![7]}else{vec![6,7]}});
        save(&path.join("report.json"), report);
        fs::write(path.join("working.pb"), grid).unwrap();
        super::manifest(&path, "qc");
    };
    capture("one", 1, 4, false, false);
    capture("two", 2, 4, false, false);
    capture("post", 3, 6, true, false);
    capture("away", 4, 4, true, false);
    capture("recalled", 5, 6, true, false);
    capture("unrelated", 6, 6, true, true);
    f.ok(&[
        "source",
        "draft",
        "--qc",
        "one/working.pb",
        "--out",
        "source.json",
    ]);
    let inspect = ["source", "install", "qc-checkpoint", "source.json"];
    let archived = f.json(&[&inspect[..], &["--capture", "one"]].concat());
    let raw = f.json(&[&inspect[..], &["--qc", "one/working.pb"]].concat());
    assert_eq!(archived["observed"], raw["observed"]);
    assert_eq!(archived["observed"]["exact_match"], true);
    assert_eq!(archived["projected_exact_match"], true);
    assert_eq!(archived["offline_only"], true);
    assert!(archived["archive_fingerprint"].is_string());
    assert!(raw.get("archive_fingerprint").is_none());
    let renamed = f.json(&[&inspect[..], &["--capture", "post"]].concat());
    assert_eq!(renamed["observed"]["exact_match"], false);
    assert_eq!(renamed["projected_exact_match"], false);
    assert_eq!(renamed["settings_match_except_create_name"], true);
    let args = [
        "source",
        "install",
        "qc-plan",
        "source.json",
        "--before",
        "one",
        "--check",
        "two",
        "--position",
        "6",
        "--name",
        "New Voice",
    ];
    let report = f.json(&args);
    assert_eq!(report["can_stage"], true);
    assert_eq!(report["device_write_allowed"], false);
    let id = report["plan_id"].as_str().unwrap();
    f.fail(
        &[&args[..], &["--plan-id", "wrong", "--stage", "local"]].concat(),
        "stale",
    );
    assert!(!f.0.join("local").exists());
    let gated = [&args[..], &["--plan-id", id]].concat();
    let stage = f.json(&[&gated[..], &["--stage", "local"]].concat());
    assert_eq!(
        stage,
        f.json(&[&gated[..], &["--verify", "local"]].concat())
    );
    let after = [
        &gated[..],
        &["--after", "post", "--away", "away", "--recalled"],
    ]
    .concat();
    let checked = f.json(&[&after[..], &["recalled"]].concat());
    assert_eq!(checked["working_grid_match"], true);
    assert_eq!(checked["preservation"]["unrelated_records_unchanged"], 255);
    assert_eq!(checked["save_verified"], false);
    f.fail(
        &[&after[..], &["unrelated"]].concat(),
        "record digests changed",
    );
    let audit = [
        "source",
        "install",
        "qc-audit",
        "source.json",
        "--position",
        "6",
        "--name",
        "New Voice",
        "--before",
        "one",
        "--after",
        "post",
        "--away",
        "away",
        "--recalled",
        "recalled",
    ];
    let old = f.json(&audit);
    assert_eq!(old["working_grid_match"], true);
    assert_eq!(
        old["preservation"]["reload"],
        checked["preservation"]["reload"]
    );
    assert_ne!(
        old["preservation"]["archive_sha256"]["before"],
        checked["preservation"]["archive_sha256"]["before"]
    );
    assert_eq!(
        old["preservation"]["archive_sha256"]["after"],
        checked["preservation"]["archive_sha256"]["after"]
    );
    assert_eq!(old["preflight_verified"], false);
    assert_eq!(old["rigzen_delivery_verified"], false);
    assert!(old.get("plan_id").is_none());
    let mut stale = audit;
    stale[15] = "post";
    f.fail(&stale, "capture_not_later");
    let mut occupied = args;
    occupied[9] = "4";
    assert_eq!(f.json(&occupied)["can_stage"], false);
    let mut collision = args;
    collision[11] = "Example";
    assert_eq!(f.json(&collision)["can_stage"], false);
}

#[test]
fn paired_qc_targets_pin_raw_directory_keys_and_the_handshake_data() {
    use super::{digest, manifest};
    let f = Fixture::empty();
    let grid = fixture_grid(true, b"Example", true);
    fs::write(f.0.join("input.pb"), &grid).unwrap();
    f.ok(&[
        "source",
        "draft",
        "--qc",
        "input.pb",
        "--out",
        "source.json",
    ]);
    let mut listing = [bytes(1, b"test-key"), bytes(3, b"Test")].concat();
    let records: Vec<_> = (0..256)
        .map(|n| {
            let r = if n == 4 {
                [bytes(1, b"existing/Hidden.pb"), bytes(3, b"Example")].concat()
            } else {
                vec![]
            };
            listing.extend(bytes(7, &r));
            digest(&r)
        })
        .collect();
    let id = |k, v| digest(&serde_json::to_vec(&(k, v)).unwrap());
    for (seq, name) in [(1u64, "first"), (2, "later")] {
        let path = f.0.join(name);
        super::qc_at(&path, 4, 0, 0);
        let mut q = super::parse_binary(&grid).unwrap();
        q.firmware = Some("4.1.0".into());
        q.active_scene = Some('A');
        let mut report = get(&path.join("report.json"));
        report["qc"] = json!(q);
        report["session"]["dirty"] = json!(false);
        report["session"]["binding"] = json!({"observed_us":seq,"device":digest(b"unit"),
            "setlist":id("qc-setlist-v1","test-key"),"preset":id("qc-preset-v1","existing/Hidden.pb"),
            "directory":digest(&listing),"records":records,"blank_records":(0u32..256).filter(|&i|i!=4).collect::<Vec<_>>()});
        save(&path.join("report.json"), report);
        fs::write(path.join("working.pb"), &grid).unwrap();
        fs::write(path.join("setlist.pb"), &listing).unwrap();
        fs::write(path.join("model-repo.bin"), b"opaque").unwrap();
        manifest(&path, "qc_target");
        f.ok(&["verify", name]);
    }
    let select = [
        "qc-select",
        "--before",
        "first",
        "--check",
        "later",
        "--position",
        "6",
    ];
    let preview = f.json(&[&select[..], &["--vacant"]].concat());
    assert_eq!(preview["review"]["sends_save"], false);
    assert_eq!(preview["review"]["position"], 6);
    assert!(!preview.to_string().contains("existing/Hidden.pb"));
    f.fail(
        &[&select[..], &["--expect-name", "Wrong"]].concat(),
        "occupied local",
    );
    f.fail(
        &[
            &select[..],
            &[
                "--vacant",
                "--execute",
                "--selection-id",
                "stale",
                "--out",
                "run",
            ],
        ]
        .concat(),
        "selection ID mismatch",
    );
    assert!(!f.0.join("run").exists());
    let mut args = [
        "source",
        "install",
        "qc-plan",
        "source.json",
        "--before",
        "first",
        "--check",
        "later",
        "--position",
        "6",
        "--name",
        "Trial",
    ];
    let trial = [&["qc-trial"][..], &args[3..]].concat();
    f.fail(
        &[&trial[..], &["--program", "1"]].concat(),
        "--installed-playlist",
    );
    f.fail(&[&trial[..], &["--verify", "run"]].concat(), "--trial-id");
    f.fail(
        &[
            &trial[..],
            &["--execute", "--trial-id", "old", "--out", "run"],
        ]
        .concat(),
        "--muted",
    );
    f.fail(
        &[
            &trial[..],
            &[
                "--audit",
                "run",
                "--execute",
                "--muted",
                "--trial-id",
                "old",
                "--out",
                "new",
            ],
        ]
        .concat(),
        "cannot be used with",
    );
    f.fail(
        &[
            &trial[..],
            &["--audit", "run", "--verify", "run", "--trial-id", "old"],
        ]
        .concat(),
        "cannot be used with",
    );
    f.fail(
        &[
            &trial[..],
            &[
                "--execute",
                "--muted",
                "--trial-id",
                "old",
                "--out",
                "run",
                "--verify",
                "old",
            ],
        ]
        .concat(),
        "cannot be used with",
    );
    assert!(!f.0.join("run").exists() && !f.0.join("new").exists());
    let build = [&["qc-build"][..], &args[3..], &["--vacant", "later"]].concat();
    f.fail(&build, "expected a QC vacant-position observation");
    let paired = [
        &build[..],
        &["--previous", "stopped", "--bypass-readback", "first"],
    ]
    .concat();
    f.fail(&paired, "--bypass-check");
    f.fail(
        &[&build[..], &["--bypass-check", "second"]].concat(),
        "--bypass-readback",
    );
    f.fail(
        &[
            &paired[..],
            &["--bypass-check", "second", "--latch-check", "third"],
        ]
        .concat(),
        "--latch-check",
    );
    let study = [
        &["qc-study"][..],
        &build[1..],
        &["--layout", "linked-serial"],
    ]
    .concat();
    f.fail(&study, "expected a QC vacant-position observation");
    f.fail(
        &[&study[..], &["--execute", "--muted", "--out", "run"]].concat(),
        "--build-id",
    );
    f.fail(
        &[
            &study[..],
            &["--execute", "--build-id", "invalid", "--out", "run"],
        ]
        .concat(),
        "--muted",
    );
    f.fail(
        &[&study[..], &["--verify", "run", "--build-id", "invalid"]].concat(),
        "--independent",
    );
    f.fail(
        &[&study[..], &["--defaults-out", "unchecked.yaml"]].concat(),
        "--verify",
    );
    f.fail(&[&study[..], &["--save"]].concat(), "--save");
    assert!(!f.0.join("unchecked.yaml").exists());
    assert!(!f.0.join("run").exists());
    f.fail(
        &[
            &build[..],
            &["--stored-ports", "--execute", "--out", "phase", "--muted"],
        ]
        .concat(),
        "--build-id",
    );
    f.fail(
        &[&build[..], &["--stored-ports", "--save"]].concat(),
        "--save",
    );
    f.fail(
        &[
            &build[..],
            &[
                "--stored-ports",
                "--inspect-models",
                "models",
                "--build-id",
                "invalid",
                "--independent",
                "other",
            ],
        ]
        .concat(),
        "--inspect-models",
    );
    let ports = [&["qc-ports"][..], &build[1..]].concat();
    f.fail(&ports, "--trial");
    let checked = [&ports[..], &["--trial", "trial"]].concat();
    f.fail(&checked, "expected a QC vacant-position observation");
    f.fail(
        &[
            &checked[..],
            &["--execute", "--build-id", "invalid", "--out", "ports"],
        ]
        .concat(),
        "--muted",
    );
    f.fail(
        &[&checked[..], &["--verify", "out", "--build-id", "invalid"]].concat(),
        "--independent",
    );
    f.fail(
        &[&checked[..], &["--observed-out", "copy.yaml"]].concat(),
        "--verify",
    );
    f.fail(&[&checked[..], &["--save"]].concat(), "--save");
    assert!(!f.0.join("copy.yaml").exists() && !f.0.join("ports").exists());
    let load = [&["qc-on-load"][..], &build[1..]].concat();
    f.fail(&load, "--program");
    f.fail(&[&load[..], &["--program", "0"]].concat(), "invalid value");
    f.fail(
        &[&load[..], &["--program", "5", "--execute", "--out", "run"]].concat(),
        "--build-id",
    );
    f.fail(
        &[
            &load[..],
            &[
                "--program",
                "5",
                "--execute",
                "--out",
                "run",
                "--build-id",
                "old",
                "--verify",
                "run",
            ],
        ]
        .concat(),
        "cannot be used with",
    );
    f.fail(
        &[
            &load[..],
            &[
                "--program",
                "5",
                "--execute",
                "--out",
                "run",
                "--build-id",
                "old",
            ],
        ]
        .concat(),
        "expected a QC vacant-position observation",
    );
    f.fail(
        &[
            &build[..],
            &["--execute", "--out", "run", "--build-id", "stale"],
        ]
        .concat(),
        "--muted",
    );
    f.fail(
        &[
            &build[..],
            &[
                "--muted",
                "--execute",
                "--out",
                "run",
                "--build-id",
                "stale",
            ],
        ]
        .concat(),
        "expected a QC vacant-position observation",
    );
    assert!(!f.0.join("run").exists());
    let report = f.json(&args);
    assert_eq!(report["can_stage"], true);
    assert_eq!(
        report["preflight"]["target_evidence"]["model_repository_bytes_match"],
        true
    );
    assert_eq!(
        report["preflight"]["target_evidence"]["model_availability_verified"],
        false
    );
    assert!(!report.to_string().contains("existing/Hidden.pb"));
    args[11] = "HIDDEN";
    assert_eq!(
        f.json(&args)["preflight"]["blockers"],
        json!(["native_filename_collision"])
    );
    args[11] = "Trial";
    let path = f.0.join("later");
    fs::write(path.join("model-repo.bin"), b"changed").unwrap();
    manifest(&path, "qc_target");
    assert_eq!(
        f.json(&args)["preflight"]["blockers"],
        json!(["model_repository_changed"])
    );
    listing.extend(value(90, 0));
    fs::write(path.join("setlist.pb"), listing).unwrap();
    manifest(&path, "qc_target");
    f.fail(&["verify", "later"], "listing disagrees");
}

#[test]
fn draft_build_and_verify_need_only_the_definition_and_exclusive_output() {
    let f = Fixture::empty();
    fs::write(f.0.join("input.pb"), complete_grid()).unwrap();
    let args = ["source", "draft", "--qc", "input.pb", "--out", "demo.json"];
    f.ok(&args);
    f.fail(&args, "without overwriting");
    let original = fs::read_to_string(f.0.join("demo.json")).unwrap();
    assert!(!original.contains("private-test-id"));
    fs::remove_file(f.0.join("input.pb")).unwrap();
    assert_eq!(fs::read_dir(&f.0).unwrap().count(), 1);
    let check = f.json(&["source", "check", "demo.json"]);
    assert_eq!(check["hardware_ready"], false);
    let firmware = f.json(&["source", "compatibility", "demo.json"]);
    assert_eq!(
        firmware["sections"]["qc"]["source_to_profile"],
        "preserve_older_metadata"
    );
    assert_eq!(firmware["sections"]["qc"]["profile"], "4.1.0");
    assert_eq!(firmware["firmware_detected"], false);
    assert_eq!(firmware["hardware_ready"], false);
    f.fail(
        &[
            "source",
            "compatibility",
            "demo.json",
            "--coros",
            "4.2.0",
            "--require-supported",
        ],
        "unsupported_coros",
    );
    assert_eq!(fs::read_to_string(f.0.join("demo.json")).unwrap(), original);
    let build = ["source", "build", "demo.json", "--out", "local"];
    let report = f.json(&build);
    f.fail(&build, "new candidate directory");
    let verify = ["source", "verify", "demo.json", "--built", "local"];
    assert_eq!(report, f.json(&verify));
    assert_eq!(report["file_readback_verified"], true);
    assert_eq!(report["definition_sha256"], check["definition_sha256"]);
    let output = f.0.join("local");
    fs::write(output.join("extra"), b"foreign").unwrap();
    f.fail(&verify, "unexpected files");
    fs::remove_file(output.join("extra")).unwrap();
    save(&output.join("report.json"), json!({"hardware_ready":true}));
    f.fail(&verify, "report.json differs");
    save(&output.join("report.json"), report);
    fs::write(output.join("qc-offline.pb"), b"changed").unwrap();
    f.fail(&verify, "qc-offline.pb differs");
    assert_eq!(fs::read_to_string(f.0.join("demo.json")).unwrap(), original);
}

#[test]
fn source_recipe_review_creates_a_separate_verified_revision_and_config() {
    let f = Fixture::empty();
    fs::write(f.0.join("input.pb"), complete_grid()).unwrap();
    f.ok(&[
        "source",
        "draft",
        "--qc",
        "input.pb",
        "--out",
        "session file.json",
    ]);
    let source = "session file.json";
    let original = get(&f.0.join(source));
    f.ok(&["profiles", "export", "qc", "--out", "qc-data.json"]);
    let configured = f.json(&[
        "--device-profile",
        "qc-data.json",
        "source",
        "mcp-config",
        source,
    ]);
    let startup = &configured["mcpServers"]["rigzen"]["args"];
    assert_eq!(startup[0], "--device-profile");
    assert!(std::path::Path::new(startup[1].as_str().unwrap()).is_absolute());
    assert_eq!(startup[2], "source");
    let config = f.json(&["source", "mcp-config", source]);
    let args = &config["mcpServers"]["rigzen"]["args"];
    assert_eq!(args[0], "source");
    assert_eq!(args[1], "mcp");
    assert_eq!(
        std::path::Path::new(args[2].as_str().unwrap())
            .canonicalize()
            .unwrap(),
        f.0.join(source).canonicalize().unwrap()
    );
    f.fail(
        &["source", "mcp-config", source, "--manual"],
        "no manual H90",
    );
    let recipe = f.ok(&[
        "source", "recipe", source, "--block", "R2C3", "--scene", "B",
    ]);
    let mut settings = rigzen_core::recipe::Recipe::parse(recipe.as_bytes()).unwrap();
    settings.qc.as_mut().unwrap().controls[0].value = -6.;
    fs::write(f.0.join("change.yaml"), settings.yaml().unwrap()).unwrap();
    let plan = f.json(&["source", "plan", source, "change.yaml"]);
    assert_eq!(plan["changes"], 1);
    let id = plan["plan_id"].as_str().unwrap();
    let mut apply = [
        "source",
        "apply",
        source,
        "change.yaml",
        "--out",
        "next.json",
        "--plan-id",
        "stale",
    ];
    f.fail(&apply, "since review");
    assert!(!f.0.join("next.json").exists());
    apply[7] = id;
    assert_eq!(f.json(&apply)["file_readback_verified"], true);
    f.fail(&apply, "without overwriting");
    assert_eq!(get(&f.0.join(source)), original);
    let mut expected = original;
    expected["qc"]["rows"][1]["cells"][2]["model"]["parameters"][0]["values"]["scenes"]["B"] =
        json!(-6.);
    assert_eq!(expected, get(&f.0.join("next.json")));
    let again = f.json(&["source", "plan", "next.json", "change.yaml"]);
    assert_eq!(again["differences"][0]["status"], "already_applied");
    assert_eq!(again["can_apply"], false);
}

#[test]
fn local_comparisons_separate_matching_settings_from_capture_state() {
    let f = Fixture::empty();
    let grid = complete_grid();
    fs::write(f.0.join("input.pb"), &grid).unwrap();
    f.ok(&["source", "draft", "--qc", "input.pb", "--out", "demo.json"]);
    let raw = f.json(&["source", "compare", "demo.json", "--qc", "input.pb"]);
    assert_eq!(raw["settings_match"], true);
    assert!(raw["observation"].is_null());
    let archive = f.0.join("capture");
    super::qc_at(&archive, 3, 0, 3);
    let mut report = get(&archive.join("report.json"));
    let mut q = super::parse_binary(&grid).unwrap();
    q.firmware = Some("4.1.0".into());
    q.active_scene = Some('D');
    report["qc"] = json!(q);
    save(&archive.join("report.json"), report);
    fs::write(archive.join("working.pb"), grid).unwrap();
    super::manifest(&archive, "qc");
    let args = ["source", "compare", "demo.json", "--qc", "capture"];
    let checked = f.json(&args);
    assert_eq!(checked["settings_match"], true);
    assert_eq!(checked["observation"]["selection_match"], false);
    assert_eq!(checked["observation"]["qc_working"]["active_scene"], "D");
    assert_eq!(
        checked["observation"]["issues"],
        json!(["qc_scene_mismatch", "qc_dirty"])
    );
    assert_eq!(checked["save_verified"], false);
    fs::write(archive.join("working.pb"), b"tampered").unwrap();
    assert!(!f.command(&args).output().unwrap().status.success());
}

#[test]
fn isolated_folder_is_exact_and_the_mcp_preview_needs_no_files_after_startup() {
    use std::{
        io::{BufRead, BufReader, Write},
        process::{Command, Stdio},
    };
    let f = Fixture::empty();
    fs::write(f.0.join("demo.pb"), complete_grid()).unwrap();
    for dst in ["used.json", "unused.json"] {
        f.ok(&["source", "draft", "--qc", "demo.pb", "--out", dst]);
    }
    let index = json!({"format":"rigzen.collection","version":1,"channel":5,"first_pc":0,"programs":[],
        "presets":{"focus":{"file":"used.json"},"extra":{"file":"unused.json"}}});
    save(&f.0.join("list.json"), index);
    let base = ["source", "isolate", "list.json", "--preset", "focus"];
    let preview = f.json(&base);
    assert_eq!(preview["file_readback_verified"], false);
    assert_eq!(preview["excluded_members"], 1);
    let out = [&base[..], &["--out", "reduced"]].concat();
    let verify = [&base[..], &["--verify", "reduced"]].concat();
    let stored = f.json(&out);
    assert_eq!(stored["file_readback_verified"], true);
    assert_eq!(stored["isolation_id"], preview["isolation_id"]);
    let dir = f.0.join("reduced");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
    assert!(dir.join("used.json").is_file());
    assert_eq!(f.json(&verify), stored);
    f.fail(&out, "new candidate directory");
    fs::create_dir(dir.join(".git")).unwrap();
    assert_eq!(f.json(&verify), stored);
    fs::write(dir.join("extra.pb"), b"unused").unwrap();
    f.fail(&verify, "unexpected file");
    fs::remove_file(dir.join("extra.pb")).unwrap();
    fs::write(dir.join("used.json"), b"changed").unwrap();
    f.fail(&verify, "differs from reconstruction");
    fs::remove_file(dir.join("used.json")).unwrap();
    f.fail(&verify, "missing file");
    let mut child = Command::new(env!("CARGO_BIN_EXE_rigzen"))
        .current_dir(&f.0)
        .args(["source", "mcp", "list.json", "--preset", "focus"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    writeln!(input,"{}",json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}})).unwrap();
    assert!(lines.next().unwrap().unwrap().contains("protocolVersion"));
    for name in ["list.json", "used.json", "unused.json", "demo.pb"] {
        fs::remove_file(f.0.join(name)).unwrap();
    }
    writeln!(
        input,
        "{}",
        json!({"jsonrpc":"2.0","method":"notifications/initialized"})
    )
    .unwrap();
    writeln!(
        input,
        "{}",
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{
            "name":"inspect_rig","arguments":{"compact":true,"isolate_source":true}
        }})
    )
    .unwrap();
    let result: serde_json::Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
    drop(input);
    assert!(child.wait().unwrap().success());
    assert_eq!(
        result["result"]["structuredContent"]["source"]["isolation"],
        preview
    );
    assert_eq!(fs::read_dir(&f.0).unwrap().count(), 1);
}

#[test]
fn collection_resolves_relative_to_index_and_never_writes_a_partial_selection() {
    let f = Fixture::empty();
    let dir = f.0.join("set");
    fs::create_dir(&dir).unwrap();
    fs::write(f.0.join("input.pb"), complete_grid()).unwrap();
    f.ok(&[
        "source",
        "draft",
        "--qc",
        "input.pb",
        "--out",
        "set/dry.json",
    ]);
    fs::remove_file(f.0.join("input.pb")).unwrap();
    let mut index = json!({"format":"rigzen.collection","version":1,"channel":9,"first_pc":0,
        "programs":[],"presets":{"dry":{"file":"dry.json"}}});
    save(&dir.join("index.json"), index.clone());
    let report = f.json(&["source", "collection", "set/index.json"]);
    assert!(report["presets"]["dry"]["pairings"].is_null());
    assert_eq!(report["programs"], json!({}));
    let expected = get(&dir.join("dry.json"));
    assert_eq!(
        f.json(&["source", "collection", "set/index.json", "--preset", "dry"]),
        expected
    );
    let args = [
        "source",
        "collection",
        "set/index.json",
        "--preset",
        "dry",
        "--out",
        "ready.json",
    ];
    index["presets"]["broken"] = json!({"file":"DRY.json"});
    save(&dir.join("index.json"), index.clone());
    f.fail(&args, "reused collection file");
    index["presets"]["broken"]["file"] = json!("broken.json");
    save(&dir.join("index.json"), index.clone());
    f.fail(&args, "missing adjacent file");
    assert!(!f.0.join("ready.json").exists());
    fs::create_dir(dir.join("broken.json")).unwrap();
    f.fail(&args, "adjacent regular source file");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("dry.json", dir.join("alias.json")).unwrap();
        index["presets"]["broken"]["file"] = json!("alias.json");
        save(&dir.join("index.json"), index.clone());
        f.fail(&args, "adjacent regular source file");
    }
    index["presets"].as_object_mut().unwrap().remove("broken");
    save(&dir.join("index.json"), index);
    f.fail(
        &[
            "source",
            "collection",
            "set/index.json",
            "--preset",
            "other",
        ],
        "unknown preset",
    );
    f.ok(&args);
    f.fail(&args, "without overwriting");
    assert_eq!(get(&f.0.join("ready.json")), expected);
    assert_eq!(
        f.json(&["source", "check", "ready.json"])["definition_sha256"],
        report["presets"]["dry"]["definition_sha256"]
    );
}

#[test]
fn state_proposals_are_source_only_and_reconstruct_a_single_bypass_value() {
    let f = Fixture::empty();
    fs::write(f.0.join("assigned.pb"), grid_with_bypass(true)).unwrap();
    f.ok(&[
        "source",
        "draft",
        "--qc",
        "assigned.pb",
        "--out",
        "dry.json",
    ]);
    let original = get(&f.0.join("dry.json"));
    let mut intent = f.json(&[
        "source",
        "recipe",
        "dry.json",
        "--block",
        "R2C3",
        "--scene",
        "D",
        "--scene-states",
    ]);
    assert_eq!(intent["controls"].as_array().unwrap().len(), 1);
    assert_eq!(intent["controls"][0]["control"], "BYPASS");
    assert_eq!(intent["controls"][0]["base"], false);
    intent["controls"][0]["value"] = json!(true);
    save(&f.0.join("states.json"), intent);
    let plan = f.json(&["source", "plan", "dry.json", "states.json"]);
    let id = plan["plan_id"].as_str().unwrap();
    assert_eq!(plan["differences"][0]["address"], "R2C3.bypass");
    f.ok(&[
        "source",
        "apply",
        "dry.json",
        "states.json",
        "--plan-id",
        id,
        "--out",
        "changed.json",
    ]);
    f.fail(
        &["source", "plan", "changed.json", "states.json"],
        "source changed",
    );
    let report = f.json(&["source", "build", "changed.json", "--out", "built"]);
    assert_eq!(
        report["definition_sha256"],
        plan["result_definition_sha256"]
    );
    let actual = super::parse_binary(&fs::read(f.0.join("built/qc-offline.pb")).unwrap()).unwrap();
    assert_eq!(
        actual.scene_controls["R2C3.bypass"],
        [false, false, false, true, false, false, false, false].map(serde_json::Value::Bool)
    );
    assert_eq!(original, get(&f.0.join("dry.json")));
}

#[test]
fn bulk_verification_checks_mapping_evidence_as_well_as_native_files() {
    let f = Fixture::empty();
    fs::write(f.0.join("demo.pb"), complete_grid()).unwrap();
    f.ok(&["source", "draft", "--qc", "demo.pb", "--out", "grid.json"]);
    fs::remove_file(f.0.join("demo.pb")).unwrap();
    let mut index = json!({"format":"rigzen.collection","version":1,"channel":2,"first_pc":1,
        "presets":{"demo":{"file":"grid.json"}},"programs":[]});
    save(&f.0.join("set.json"), index.clone());
    let build = ["source", "collection", "set.json", "--build", "result"];
    let verify = ["source", "collection", "set.json", "--verify", "result"];
    let out = f.0.join("result");
    let report = f.json(&build);
    f.fail(&build, "new candidate directory");
    assert_eq!(report, f.json(&verify));
    assert_eq!(report["file_readback_verified"], true);
    assert_eq!(report["hardware_ready"], false);
    assert_eq!(fs::read_dir(&out).unwrap().count(), 2);
    index["channel"] = json!(3);
    save(&f.0.join("set.json"), index.clone());
    f.fail(&verify, "report.json differs");
    index["channel"] = json!(2);
    save(&f.0.join("set.json"), index.clone());
    fs::write(out.join("unknown"), b"extra").unwrap();
    f.fail(&verify, "unexpected files");
    fs::remove_file(out.join("unknown")).unwrap();
    fs::write(out.join("qc-001-offline.pb"), b"changed").unwrap();
    f.fail(&verify, "differs from reconstruction");
    index["presets"]["later"] = json!({"file":"missing.json"});
    save(&f.0.join("set.json"), index);
    f.fail(
        &["source", "collection", "set.json", "--build", "partial"],
        "missing adjacent file",
    );
    assert!(!f.0.join("partial").exists());
}

#[test]
fn a_collection_edit_writes_only_the_index_and_declared_members_to_a_new_directory() {
    let f = Fixture::empty();
    let index = json!({"format":"rigzen.collection","version":1,"channel":6,"first_pc":0,
        "programs":[],"presets":{"test rig":{"file":"one.json"},"spare":{"file":"two.json"}}});
    save(&f.0.join("set.json"), index);
    fs::write(f.0.join("original.pb"), grid_with_bypass(true)).unwrap();
    for file in ["one.json", "two.json"] {
        f.ok(&["source", "draft", "--qc", "original.pb", "--out", file]);
    }
    let original = fs::read(f.0.join("one.json")).unwrap();
    let config = f.json(&["source", "mcp-config", "set.json", "--preset", "test rig"]);
    assert_eq!(
        config["mcpServers"]["rigzen"]["args"][3],
        "--preset=test rig"
    );
    let mut request = f.json(&[
        "source",
        "recipe",
        "set.json",
        "--preset",
        "test rig",
        "--scene-states",
        "--scene",
        "B",
    ]);
    request["controls"][0]["value"] = json!(true);
    save(&f.0.join("change.json"), request);
    let plan = f.json(&[
        "source",
        "plan",
        "set.json",
        "change.json",
        "--preset",
        "test rig",
    ]);
    let id = plan["plan_id"].as_str().unwrap();
    let args = [
        "source",
        "apply",
        "set.json",
        "change.json",
        "--preset",
        "test rig",
        "--plan-id",
        id,
        "--out",
        "revision",
    ];
    fs::write(f.0.join("two.json"), [original.as_slice(), b" "].concat()).unwrap();
    f.fail(&args, "since review");
    let out = f.0.join("revision");
    assert!(!out.exists());
    fs::write(f.0.join("two.json"), &original).unwrap();
    let result = f.json(&args);
    assert_eq!(result["collection_revision"], plan["collection_revision"]);
    assert_eq!(
        result["collection_revision"]["changed_files"],
        json!(["one.json"])
    );
    assert_eq!(result["file_readback_verified"], true);
    f.fail(&args, "new candidate directory");
    assert_eq!(fs::read_dir(&out).unwrap().count(), 3);
    assert_eq!(fs::read(f.0.join("one.json")).unwrap(), original);
    assert_eq!(fs::read(out.join("two.json")).unwrap(), original);
    assert_eq!(
        fs::read(out.join("set.json")).unwrap(),
        fs::read(f.0.join("set.json")).unwrap()
    );
    let recomputed = f.json(&["source", "collection", "revision/set.json"]);
    assert_eq!(
        recomputed["collection_sha256"],
        result["collection_revision"]["collection_sha256"]
    );
    assert_eq!(
        recomputed["presets"]["test rig"]["definition_sha256"],
        plan["result_definition_sha256"]
    );
    let summary = f.json(&[
        "source",
        "diff",
        "--collection",
        "set.json",
        "revision/set.json",
    ]);
    assert_eq!(
        summary["collection_changes"]["affected_presets"],
        json!(["test rig"])
    );
    assert_eq!(summary["mapping_match"], true);
    assert_eq!(summary["candidates_by_target_match"], false);
    assert_eq!(
        summary["differences"][0]["path"],
        "/members/one.json/qc/rows/1/cells/2/bypass/scenes/B"
    );
    let pair = f.json(&["source", "diff", "one.json", "revision/one.json"]);
    assert_eq!(pair["definition_match"], false);
    assert_eq!(pair["difference_count"], 1);
    f.fail(
        &["source", "diff", "set.json", "revision/set.json"],
        "checking earlier revision",
    );
    fs::write(out.join("two.json"), b"invalid").unwrap();
    f.fail(
        &[
            "source",
            "diff",
            "--collection",
            "set.json",
            "revision/set.json",
        ],
        "checking later revision",
    );
}
