use super::*;
use crate::{h90::source::tests::program, qc::source::tests::grid};

const LOAD: Load = Load {
    channel: 6,
    slot: 1,
    first_pc: 0,
};
const MANUAL: Manual = Manual {
    slot: 12,
    scene: 'F',
};

fn draft() -> Source {
    Source::draft(
        Some(&grid()),
        Some(&program(false, None)),
        Some(&program(true, Some(42))),
        Some(LOAD),
        Some(MANUAL),
    )
    .unwrap()
}

fn compile(v: &Value) -> Result<Built> {
    Source::parse(&serde_json::to_vec(v)?)?.build()
}

#[test]
fn reconstruct_pairing_from_json_alone_with_a_sparse_program_change_zero() {
    let mut input: Value = serde_json::from_slice(&draft().json().unwrap()).unwrap();
    input["qc"]["midi"]["on_load"]["5"]
        .as_object_mut()
        .unwrap()
        .remove("param3");
    let rebuilt = compile(&input).unwrap();
    let report = &rebuilt.report;
    assert_eq!(report["hardware_ready"], false);
    assert_eq!(report["pairings"]["program_change"], 0);
    assert_eq!(report["pairings"]["midi_index"], 5);
    assert_eq!(report["pairings"]["default_scene"], "C");
    assert_eq!(report["pairings"]["manual"]["scene"], "F");
    assert_eq!(
        report["qc"]["coverage"]["protected_controls"]["R1C4.param[5]"]["reason"],
        "unresolved_LOG_SKEW"
    );
    assert_eq!(
        report["h90"]["assignments"]["A.mmix.midi_cc"]["status"],
        "absent"
    );
    assert_eq!(
        report["manual_h90"]["assignments"]["A.mmix.midi_cc"]["cc"],
        42
    );
    assert_eq!(rebuilt.files["qc-offline.pb"], grid());
    assert_eq!(rebuilt.files["h90-offline.pgm90"], program(false, None));
    assert_eq!(
        rebuilt.files["manual-h90-offline.pgm90"],
        program(true, Some(42))
    );
    input["qc"]["midi"]["on_load"] = json!({});
    assert!(compile(&input).is_err());
}

#[test]
fn only_declared_recipe_values_can_change_and_other_material_is_preserved() {
    let original = draft();
    let before = original.build().unwrap();
    let mut input = serde_json::to_value(original).unwrap();
    input["qc"]["rows"][0]["cells"][0]["model"]["parameters"][2]["values"]["scenes"]["D"] =
        json!(5.);
    input["manual_h90"]["a"]["algorithm"]["controls"]["dcay"] = json!(2.375);
    let after = compile(&input).unwrap();
    assert_eq!(
        after.files["h90-offline.pgm90"],
        before.files["h90-offline.pgm90"]
    );
    assert_ne!(
        after.files["manual-h90-offline.pgm90"],
        before.files["manual-h90-offline.pgm90"]
    );
    assert_ne!(after.files["qc-offline.pb"], before.files["qc-offline.pb"]);
    let again = Source::draft(
        Some(&after.files["qc-offline.pb"]),
        Some(&after.files["h90-offline.pgm90"]),
        Some(&after.files["manual-h90-offline.pgm90"]),
        Some(LOAD),
        Some(MANUAL),
    )
    .unwrap();
    let round = &after.report["qc"]["rounding"];
    assert_eq!(round.as_array().unwrap().len(), 1);
    assert_eq!(round[0]["address"], "R1C1.param[2]");
    assert_eq!(round[0]["scene"], "D");
    assert_eq!(round[0]["requested"], 5.);
    let readback = round[0]["reconstructed"].as_f64().unwrap();
    assert!((readback - 5.).abs() < 1e-6);
    assert_eq!(((readback - 1.) / 9.) as f32, 4.0_f32 / 9.);
    input["qc"]["rows"][0]["cells"][0]["model"]["parameters"][2]["values"]["scenes"]["D"] =
        json!(readback);
    assert_eq!(serde_json::to_value(again).unwrap(), input);
}

#[test]
fn reject_conflicting_roles_unproven_edits_missing_scenes_and_dangling_dependencies() {
    let original = serde_json::to_value(draft()).unwrap();
    for (pointer, value) in [
        ("/pairings/on_preset_load/channel", json!(1)),
        ("/pairings/on_preset_load/first_pc", json!(1)),
        ("/pairings/manual/slot", json!(1)),
        ("/pairings/manual/scene", json!("X")),
        ("/manual_h90", Value::Null),
        ("/dependencies/qc/models", json!([])),
        (
            "/qc/rows/0/cells/0/model/parameters/2/values/scenes",
            json!({"D":3.}),
        ),
        (
            "/qc/rows/0/cells/0/model/parameters/1/values/scenes/A",
            json!(true),
        ),
        (
            "/qc/rows/0/cells/3/model/parameters/5/values/shared/float_value",
            json!(0.5),
        ),
        ("/qc/rows/0/cells/0/bypass/scenes/B", json!(true)),
        (
            "/qc/rows/0/cells/0/model/parameters/0/values/shared",
            json!(1000.),
        ),
        ("/h90/a/algorithm/controls/dcay", json!(-1)),
        ("/h90/a/algorithm/assignments/1/start", json!(0.5)),
        ("/manual_h90/routing", json!("series")),
    ] {
        let mut modified = original.clone();
        let field = modified.pointer_mut(pointer).unwrap();
        assert_ne!(*field, value, "{pointer}");
        *field = value;
        assert!(compile(&modified).is_err(), "accepted {pointer}");
    }
}

#[test]
fn reject_duplicate_nested_keys_and_unknown_native_fields_in_source_only() {
    let doc = serde_json::to_string(&draft()).unwrap();
    for (field, replacement) in [
        (r#""dcay":"#, r#""dcay":5,"dc\u0061y":"#),
        (r#""param3":"#, r#""param_3":0,"param3":"#),
        (r#""on_load":{"5":"#, r#""on_load":{"05":"#),
    ] {
        let changed = doc.replacen(field, replacement, 1);
        assert_ne!(doc, changed);
        assert!(
            Source::parse(changed.as_bytes()).is_err(),
            "accepted {field}"
        );
    }
}

#[test]
fn source_review_guards_manual_program_and_preserves_every_other_setting() {
    use crate::recipe::Recipe;
    let session = draft().session(true).unwrap();
    let mut recipe = Recipe::focused(session.rig(), Some("A"), None).unwrap();
    let controls = &mut recipe.h90.as_mut().unwrap().controls;
    let decay = controls.iter_mut().find(|s| s.address == "A.dcay").unwrap();
    decay.value = 2.375;
    let mix = controls.iter_mut().find(|s| s.address == "A.mmix").unwrap();
    mix.base = 99.;
    mix.value = 99.;
    let plan = session.plan(&recipe).unwrap();
    assert_eq!(plan["changes"], 1);
    assert_eq!(plan["conflicts"], 0);
    assert_eq!(plan["can_apply"], true);
    assert_eq!(plan["source"]["selected_h90"], "manual_h90");
    assert_eq!(plan["differences"][0]["status"], "preserve_manual");
    let id = plan["plan_id"].as_str().unwrap();
    let output = session.apply(&recipe, id).unwrap();
    let mut expected: Value = serde_json::from_slice(&draft().json().unwrap()).unwrap();
    expected["manual_h90"]["a"]["algorithm"]["controls"]["dcay"] = json!(2.375);
    assert_eq!(serde_json::from_slice::<Value>(&output).unwrap(), expected);
    let applied = Source::parse(&output).unwrap().session(true).unwrap();
    let replay = applied.plan(&recipe).unwrap();
    assert_eq!(replay["can_apply"], false);
    assert!(applied.apply(&recipe, id).is_err());
    assert!(
        applied
            .apply(&recipe, replay["plan_id"].as_str().unwrap())
            .is_err()
    );
    let controls = &mut recipe.h90.as_mut().unwrap().controls;
    let mix = controls.iter_mut().find(|s| s.address == "A.mmix").unwrap();
    mix.value = 19.;
    let conflicted = session.plan(&recipe).unwrap();
    assert_eq!(conflicted["conflicts"], 1);
    assert_eq!(conflicted["can_apply"], false);
    assert!(
        session
            .apply(&recipe, conflicted["plan_id"].as_str().unwrap())
            .is_err()
    );
}

#[test]
fn qc_recipe_is_bound_to_both_programs_selection_and_exact_requested_change() {
    use crate::recipe::Recipe;
    let session = draft().session(false).unwrap();
    let mut recipe = Recipe::focused(session.rig(), Some("R1C1"), Some('D')).unwrap();
    assert_eq!(recipe.qc.as_ref().unwrap().controls.len(), 1);
    recipe.qc.as_mut().unwrap().controls[0].value = 5.;
    let review = session.plan(&recipe).unwrap();
    let id = review["plan_id"].as_str().unwrap();
    assert_eq!(review["rounding"][0]["scene"], "D");
    let bytes = session.apply(&recipe, id).unwrap();
    let mut expected: Value = serde_json::from_slice(&draft().json().unwrap()).unwrap();
    expected["qc"]["rows"][0]["cells"][0]["model"]["parameters"][2]["values"]["scenes"]["D"] =
        json!(5.);
    assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), expected);
    assert!(draft().session(true).unwrap().apply(&recipe, id).is_err());
    let mut other = serde_json::to_value(draft()).unwrap();
    other["manual_h90"]["a"]["algorithm"]["controls"]["dcay"] = json!(7.);
    let stale = Source::parse(&serde_json::to_vec(&other).unwrap())
        .unwrap()
        .session(false)
        .unwrap();
    assert!(stale.apply(&recipe, id).is_err());
    recipe.qc.as_mut().unwrap().controls[0].value = 6.;
    assert!(session.apply(&recipe, id).is_err());
    recipe.qc.as_mut().unwrap().controls[0].address = "R1C1.param[1]".into();
    assert!(session.plan(&recipe).is_err());
    assert!(
        Source::draft(Some(&grid()), None, None, None, None)
            .unwrap()
            .session(true)
            .is_err()
    );
}

#[test]
fn file_comparison_checks_every_role_and_distinguishes_missing_zero_and_absent() {
    let source = draft();
    let mut q = grid();
    let mut h = program(false, None);
    let alt = program(true, Some(42));
    q.extend([0x1a, 1, b'x']);
    let matched = source
        .compare_files(Some(&q), Some(&h), Some(&alt))
        .unwrap();
    assert_eq!(matched["settings_match"], true);
    assert_eq!(matched["save_verified"], false);
    assert_eq!(matched["recall_cause_verified"], false);
    assert!(source.compare_files(Some(&q), Some(&h), None).is_err());
    assert!(
        source
            .compare_files(Some(&q), Some(&[1, 2]), Some(&alt))
            .is_err()
    );
    let swapped = source
        .compare_files(Some(&q), Some(&alt), Some(&h))
        .unwrap();
    assert_eq!(swapped["sections"]["qc"]["settings_match"], true);
    assert_eq!(swapped["sections"]["h90"]["settings_match"], false);
    assert_eq!(swapped["sections"]["manual_h90"]["settings_match"], false);
    h = program(false, Some(0));
    let mismatch = source
        .compare_files(Some(&q), Some(&h), Some(&alt))
        .unwrap();
    assert_eq!(mismatch["difference_count"], 1);
    assert_eq!(mismatch["differences"][0]["kind"], "unexpected");
    assert_eq!(mismatch["differences"][0]["observed"]["cc"], 0);
    let mut no_message = qc::source::Definition::read(&q).unwrap();
    no_message.midi.on_load.clear();
    let silent = source
        .compare_files(
            Some(&no_message.encode().unwrap()),
            Some(&program(false, None)),
            Some(&alt),
        )
        .unwrap();
    assert_eq!(silent["difference_count"], 1);
    assert_eq!(silent["differences"][0]["path"], "/qc/midi/on_load/5");
    assert_eq!(silent["differences"][0]["kind"], "missing");
    assert_eq!(silent["differences"][0]["expected"]["param3"], 0);
}
