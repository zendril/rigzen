use base64::{Engine, engine::general_purpose::STANDARD};
use rigzen_core::{MAX_INPUT_BYTES, Rig, h90};
use serde_json::{Value, json};

fn snapshot() -> Value {
    let mut rows = vec![json!({"in_portid":0,"out_portid":0,"models":vec![json!({});8]}); 4];
    let mut flags = vec![json!({"colBypass":vec![json!({});8]}); 4];
    let mut bypass = vec![json!({}); 8];
    bypass[7] = json!({"bypass":true});
    flags[2]["colBypass"][4]["sceneBypass"] = json!(bypass);
    let mut levels = vec![json!({"float_value":0.5}); 8];
    levels[7] = json!({"float_value":0.75});
    rows[2]["mixer"] = json!([{"hash":42,"params":[{"scene_mode":true,"param_values":levels}]}]);
    rows[2]["models"][4] =
        json!({"hash":123,"params":[{"scene_mode":false,"param_values":levels}]});
    json!({"firmware":"test","active_scene":null,"preset":{"name":"Test",
        "default_scene":3,"scene_labels":["A","B","C","D","E","F","G","H"],
        "author_id":"redacted-test-id","chains":rows,"bypass":flags}})
}

fn discrete(model: u32, off: Value, on: Value) -> Rig {
    let mut source = snapshot();
    let mut rows = vec![off; 8];
    rows[4] = on;
    source["preset"]["chains"][2]["models"][4] = json!({"hash":model,"params":[
        {},
        {"scene_mode":true,"param_values":rows},
        {},
        {"scene_mode":true,"param_values":vec![json!({"float_value":0.5});8]}
    ]});
    source["preset"]["bypass"][2]["colBypass"][4]["sceneMode"] = json!(true);
    Rig::inspect(Some(source.to_string().as_bytes()), None).unwrap()
}

#[test]
fn switches_and_bypass_are_read_only_and_visible_outside_schema_one() {
    use rigzen_core::recipe::Recipe;
    for model in [1181, 1183] {
        let rig = discrete(
            model,
            json!({"float_value":0.0}),
            json!({"float_value":1.0}),
        );
        let a = rig.qc_patch(Some('A')).unwrap();
        let e = rig.qc_patch(Some('e')).unwrap();
        let key = "R3C5.param[1]";
        assert_eq!(a["qc"]["controls"][key]["values"], json!({"A":false}));
        assert_eq!(e["qc"]["controls"][key]["values"], json!({"E":true}));
        assert_eq!(e["qc"]["controls"][key]["name"], "BRIGHT");
        assert_eq!(e["qc"]["controls"][key]["recipe_covered"], false);
        assert_eq!(e["qc"]["default_scene"], "D");
        assert_eq!(e["qc"]["scene_labels"]["E"], "E");
        let full = rig.qc_patch(None).unwrap();
        let bypass = &full["qc"]["controls"]["R3C5.bypass"];
        assert_eq!(bypass["scene_mode"], true);
        assert_eq!(bypass["values"]["A"], false);
        assert_eq!(bypass["values"]["H"], true);
        assert!(
            full["coverage"]["schema_1_omissions"]
                .as_array()
                .unwrap()
                .contains(&json!(key))
        );
        assert!(full.get("capture_id").is_none());
        assert!(!full.to_string().contains("redacted-test-id"));
        let diff = rig.compare("A", "E").unwrap();
        assert_eq!(diff.coverage.schema_1_omissions, [key]);
        assert_eq!(diff.changes[0].name, Some("BRIGHT"));
        assert_eq!(diff.changes[0].before_state, Some(false));
        assert_eq!(diff.changes[0].after_state, Some(true));
        let mut recipe = Recipe::focused(&rig, Some("R3C5"), Some('E')).unwrap();
        let controls = &mut recipe.qc.as_mut().unwrap().controls;
        assert_eq!(controls.len(), 1);
        controls[0].address = key.into();
        controls[0].control = "BRIGHT".into();
        assert!(recipe.plan(&rig).is_err());
    }
}

#[test]
fn never_guess_unknown_switch_types_or_states() {
    for (model, on) in [
        (1183, json!({"float_value":0.5})),
        (1181, json!({"int_value":1})),
        (123, json!({"float_value":1.0})),
    ] {
        let rig = discrete(model, json!({"float_value":0.0}), on);
        let diff = rig.compare("A", "E").unwrap();
        assert_eq!(diff.coverage.unresolved, ["R3C5.param[1]"]);
        assert!(diff.changes[0].after_state.is_none());
        let patch = rig.qc_patch(Some('A')).unwrap();
        assert_eq!(
            patch["qc"]["controls"]["R3C5.param[1]"]["kind"],
            "unresolved"
        );
        assert!(patch["qc"]["controls"]["R3C5.param[1]"]["values"]["A"].is_null());
    }
}

#[test]
fn separates_lane_controls_from_grid_bypass_and_ignores_unassigned_values() {
    let rig = Rig::inspect(Some(snapshot().to_string().as_bytes()), None).unwrap();
    let view = serde_json::to_value(&rig).unwrap();
    assert_eq!(view["qc"]["default_scene"], "D");
    assert!(view["qc"]["active_scene"].is_null());
    assert!(!view.to_string().contains("redacted-test-id"));
    let diff = rig.compare("a", "H").unwrap();
    assert_eq!(diff.changes.len(), 2);
    let lane = diff
        .changes
        .iter()
        .find(|c| c.address == "R3.mixer[0].param[0]")
        .unwrap();
    assert_eq!(lane.after["float_value"], 0.75);
    let bypass = diff
        .changes
        .iter()
        .find(|c| c.address == "R3C5.bypass")
        .unwrap();
    assert_eq!(bypass.before, false);
    assert_eq!(bypass.after, true);
    assert!(rig.compare("A", "B").unwrap().changes.is_empty());
    assert!(rig.compare("I", "B").is_err());
    assert!(rig.compare("", "B").is_err());
}

#[test]
fn incomplete_snapshots_cannot_produce_a_clean_diff() {
    for path in [
        "/preset/chains",
        "/preset/chains/2/models",
        "/preset/chains/2/mixer/0/params/0/param_values",
        "/preset/bypass/2/colBypass/4/sceneBypass",
    ] {
        let mut data = snapshot();
        data.pointer_mut(path)
            .unwrap()
            .as_array_mut()
            .unwrap()
            .pop();
        assert!(
            Rig::inspect(Some(data.to_string().as_bytes()), None).is_err(),
            "{path}"
        );
    }
    let mut data = snapshot();
    data["active_scene"] = json!(8);
    assert!(Rig::inspect(Some(data.to_string().as_bytes()), None).is_err());
}

// Construct synthetic H90 tables from relative references, including a shared label vtable.
struct Tables(Vec<u8>);
impl Tables {
    fn append(&mut self, bytes: &[u8]) -> usize {
        let start = self.0.len();
        self.0.extend(bytes);
        self.0.resize(self.0.len().next_multiple_of(4), 0);
        start
    }
    fn table(&mut self, fields: &[u16]) -> usize {
        let mut header = vec![4 + 2 * fields.len() as u16, 4 + 4 * fields.len() as u16];
        header.extend(fields);
        let vt = self.append(
            &header
                .iter()
                .flat_map(|n| n.to_le_bytes())
                .collect::<Vec<_>>(),
        );
        let table = self.append(&vec![0; header[1] as usize]);
        self.0[table..table + 4].copy_from_slice(&((table - vt) as i32).to_le_bytes());
        table
    }
    fn point(&mut self, src: usize, dst: usize) {
        self.0[src..src + 4].copy_from_slice(&((dst - src) as u32).to_le_bytes())
    }
    fn text(&mut self, src: usize, text: &str, include_nul: bool) {
        let len = text.len() as u32 + u32::from(include_nul);
        let pos = self.append(&len.to_le_bytes());
        self.point(src, pos);
        self.append(format!("{text}\0").as_bytes());
    }
}
fn program(raw: &str) -> Vec<u8> {
    let mut t = Tables(vec![0; 16]);
    let root = t.table(&[4, 0, 12, 16]);
    t.point(0, root);
    let meta = t.table(&[0, 8, 0, 16, 20]);
    t.point(root + 4, meta);
    t.text(meta + 8, "Mock", false);
    let a = t.append(&[0; 12]);
    let b = t.table(&[0, 8]);
    // A uses B's vtable, located after A.
    t.0[a..a + 4].copy_from_slice(&(-12_i32).to_le_bytes());
    t.point(meta + 16, a);
    t.point(meta + 20, b);
    t.text(a + 8, "Default", false);
    t.text(b + 8, "Second", false);
    let empty = t.table(&[0]);
    let effect = t.table(&[4]);
    t.point(root + 12, empty);
    t.point(root + 16, effect);
    t.text(effect + 4, &STANDARD.encode(raw), true);
    t.0
}

#[test]
fn h90_preserves_side_and_unknown_controls() {
    let data = program(r#"{"algorithm_name":"Uncatalogued","other":-19}"#);
    let p = h90::parse(&data).unwrap();
    assert_eq!(p.name, "Mock");
    assert_eq!(p.preset_labels[&'A'], "Default");
    assert_eq!(p.preset_labels[&'B'], "Second");
    assert!(!p.algorithm_data.contains_key(&'A'));
    assert_eq!(p.algorithm_data[&'B']["other"], -19);
    let rig = Rig::inspect(None, Some(&data)).unwrap();
    assert!(rig.compare("A", "B").is_err());
}

#[test]
fn rejects_corrupt_tables_and_ambiguous_algorithm_data() {
    for raw in [
        r#"{"algorithm_name":"X","mix":1,"mix":2}"#,
        r#"{"mix":0}"#,
        "{}{}",
    ] {
        assert!(h90::parse(&program(raw)).is_err());
    }
    let mut data = program(r#"{"algorithm_name":"Test"}"#);
    for end in 0..data.len() - 3 {
        assert!(h90::parse(&data[..end]).is_err())
    }
    data[..4].copy_from_slice(&0xffff_fffc_u32.to_le_bytes());
    assert!(h90::parse(&data).is_err());
    assert!(h90::parse(&vec![0; MAX_INPUT_BYTES + 1]).is_err());
    assert!(Rig::inspect(None, None).is_err());
}
