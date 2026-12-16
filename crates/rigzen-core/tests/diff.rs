use rigzen_core::{Rig, diff::compare, digest};
use serde_json::{Value, json};

fn export() -> Value {
    let mut rows = vec![json!({"in_portid":0,"out_portid":0,"models":vec![json!({});8]}); 4];
    let levels = vec![json!({"float_value":0.5}); 8];
    rows[0]["models"][1] = json!({"hash":16005,"params":[
        {"scene_mode":true,"param_values":levels},
        {"scene_mode":false,"param_values":levels}
    ]});
    let mut mask = vec![json!({"colBypass":vec![json!({});8]}); 4];
    mask[0]["colBypass"][1] = json!({"sceneBypass":vec![json!({});8]});
    json!({"firmware":"test","active_scene":null,"preset":{
        "name":"Synthetic","default_scene":0,"scene_labels":["A","B","C","D","E","F","G","H"],
        "chains":rows,"bypass":mask
    }})
}

fn snapshot(data: &Value) -> Rig {
    Rig::inspect(Some(data.to_string().as_bytes()), None).unwrap()
}

#[test]
fn separates_input_digests_from_decoded_changes() {
    let a = export();
    let mut b = a.clone();
    b["preset"]["author_id"] = json!("private-omitted");
    let first = snapshot(&a);
    let unchanged = compare(&first, &first).unwrap();
    assert!(unchanged.inputs_equal && unchanged.projection_equal);
    let report = compare(&first, &snapshot(&b)).unwrap();
    assert!(!report.inputs_equal);
    assert_eq!(report.before_sha256, digest(a.to_string().as_bytes()));
    assert_eq!(report.after_sha256, digest(b.to_string().as_bytes()));
    assert!(report.projection_equal && report.changes.is_empty());
    assert!(
        !serde_json::to_string(&report)
            .unwrap()
            .contains("private-omitted")
    );
}

#[test]
fn retains_raw_types_and_scene_letter_without_duplicate_conversions() {
    let before = snapshot(&export());
    let mut after = export();
    after["preset"]["chains"][0]["models"][1]["params"][0]["param_values"][7]["float_value"] =
        json!(0.75);
    after["preset"]["bypass"][0]["colBypass"][1]["sceneBypass"][2] = json!({"bypass":true});
    after["active_scene"] = json!(1);
    let after = snapshot(&after);
    let report = compare(&before, &after).unwrap();
    assert!(!report.projection_equal);
    let old = serde_json::to_value(&before).unwrap();
    let new = serde_json::to_value(&after).unwrap();
    for field in &report.changes {
        assert_eq!(old.pointer(&field.path), field.before.as_ref());
        assert_eq!(new.pointer(&field.path), field.after.as_ref());
    }
    let changes = serde_json::to_value(report.changes).unwrap();
    assert_eq!(
        changes,
        json!([
            {"path":"/qc/active_scene","before":null,"after":"B"},
            {"path":"/qc/scene_controls/R1C2.bypass/2","scene":"C","before":false,"after":true},
            {"path":"/qc/scene_controls/R1C2.param[0]/7/float_value","scene":"H","before":0.5,"after":0.75}
        ])
    );
}

#[test]
fn performance_changes_are_independent_of_parameter_and_bypass_values() {
    let mut old = export();
    old["preset"]["scene_colors"] = json!([0, 0, 0, 0, 0, 0, 0, 0]);
    old["preset"]["bypass"][0]["colBypass"][1]["sceneMode"] = json!(false);
    let mut new = old.clone();
    new["preset"]["scene_colors"][1] = json!(7);
    new["preset"]["bypass"][0]["colBypass"][1]["sceneMode"] = json!(true);
    new["preset"]["stomp_mode_assignments"] =
        json!([{"column":1,"stomp_index":2,"type":"PRIMARY"}]);
    let before = snapshot(&old);
    let after = snapshot(&new);
    let report = compare(&before, &after).unwrap();
    assert_eq!(
        report
            .changes
            .iter()
            .map(|c| c.path.as_str())
            .collect::<Vec<_>>(),
        [
            "/qc/bypass_modes/R1C2.bypass",
            "/qc/performance/colors/B",
            "/qc/performance/stomps/assignments/0",
        ]
    );
    for change in report.changes {
        assert_eq!(json!(before).pointer(&change.path), change.before.as_ref());
        assert_eq!(json!(after).pointer(&change.path), change.after.as_ref());
    }
}

fn hid(command: u8) -> [u8; 129] {
    let mut bytes = [0; 129];
    bytes[..4].copy_from_slice(&[1, 8, 0xc0, command]);
    bytes
}

#[test]
fn handles_added_fields_and_refuses_incompatible_inputs() {
    let a = Rig::from_files(None, None, None, Some(&hid(99))).unwrap();
    let b = Rig::from_files(None, None, None, Some(&hid(10))).unwrap();
    let report = compare(&a, &b).unwrap();
    assert_eq!(report.kind, "hid");
    assert_eq!(report.changes.len(), 2);
    let before = snapshot(&export());
    let mut data = export();
    data["preset"]["midi_messages"] = json!([{"type":3,"channel":2}]);
    let change = compare(&before, &snapshot(&data)).unwrap();
    assert_eq!(change.changes.len(), 1);
    let added = serde_json::to_value(&change.changes[0]).unwrap();
    assert_eq!(added["path"], "/qc/midi/midi_messages/0");
    assert!(added.get("before").is_none());
    assert_eq!(added["after"]["channel"], 2);
    let mixed = Rig::from_files(
        Some(data.to_string().as_bytes()),
        None,
        None,
        Some(&hid(10)),
    )
    .unwrap();
    assert!(compare(&before, &mixed).is_err());
    assert!(compare(&before, &a).is_err());
    assert!(compare(&before, &Rig::demo()).is_err());
}

#[test]
fn an_oversized_diff_fails_instead_of_reporting_only_some_changes() {
    let left = hid(10).repeat(2100);
    let right = hid(99).repeat(2100);
    let make = |bytes: &[u8]| Rig::from_files(None, None, None, Some(bytes)).unwrap();
    assert!(
        compare(&make(&left), &make(&right))
            .err()
            .unwrap()
            .to_string()
            .contains("changes")
    );
}
