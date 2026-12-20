use super::*;
use crate::h90::assignments::performance_with;

fn sample() -> Result<NativeLibrary> {
    let (mut lib, _) = super::super::tests::samples()?;
    let bytes = crate::h90::source::tests::program(false, Some(20));
    let effect = Effect::read(&crate::h90::parse_native(&bytes)?, 0)?;
    lib.examples.get_mut("Room").unwrap()[0].effect = effect;
    Ok(lib)
}

const PAIR: &[u8] = br#"format: rigzen.h90.draft
version: 1
name: Existing mappings
a: {algorithm: Room}
b: {algorithm: Spring, reference: 2}
"#;

#[test]
fn verified_replacements_preserve_knobs_and_independently_decode_on_both_sides() -> Result<()> {
    let lib = sample()?;
    let base = lib.compile(PAIR, None)?;
    let details = lib.summary(Some("Room"));
    let room = &details["effects"]["Room"]["choices"][0];
    assert_eq!(
        room["editable_assignments"]["Mix"]["allowed_cc"],
        json!([20, 21])
    );
    assert_eq!(room["editable_assignments"]["Decay"]["hot_switch"], 2);
    assert_eq!(
        room["editable_assignments"]["Diffusion"]["replace_only"],
        true
    );
    assert!(room["editable_controls"].get("Mix").is_none());
    let edits = Adjustment::parse_list(
        br#"[
        {"at":"a.assignments","control":"Decay","value":{"hot_switch":2,"end":0.5}},
        {"at":"a.assignments","control":"Diffusion","value":{"expression":[1,0.25]}},
        {"at":"a.assignments","control":"Mix","value":{"midi_cc":21,"range":[0.75,0.25]}},
        {"at":"b.assignments","control":"Tremolo Speed","value":{"expression":[1,0]}},
        {"at":"B","control":"Tension","value":39}
    ]"#,
    )?;
    let changed = lib.compile(PAIR, Some(&edits))?;
    assert_eq!(changed.report["changed_assignments"], json!([3, 1]));
    assert_eq!(changed.report["preserved_assignments"], json!([0, 1]));
    let data = changed.program.offline()?;
    let p = crate::h90::parse_native(&data)?;
    let perf = performance_with(&p, |s| BOOK.named(if s == 'A' { "Room" } else { "Spring" }));
    assert_eq!(perf["unresolved"], json!([]));
    let assignments = &perf["assignments"];
    assert_eq!(assignments["A.mmix.midi_cc"]["cc"], 21);
    assert_eq!(
        assignments["A.mmix.midi_cc"]["raw_endpoints"],
        json!([0.75, 0.25])
    );
    assert_eq!(
        assignments["A.dcay.hot_switch"]["raw_endpoints"],
        json!([0., 0.5])
    );
    assert_eq!(
        assignments["A.diff.expression"]["raw_endpoints"],
        json!([1., 0.25])
    );
    assert_eq!(
        assignments["B.tspd.expression"]["raw_endpoints"],
        json!([1., 0.])
    );
    assert_eq!(assignments["B.tspd.expression"]["source_code"], 1);
    let room = changed.program.effects[0].verified_assignments("Room", 'A');
    assert!(room.values().any(|v| v["control"] == "Mix"
        && v["current"]["midi_cc"] == 21
        && v["working_write"] == false));
    let spring = changed.program.effects[1].verified_assignments("Spring", 'B');
    assert!(
        spring
            .values()
            .any(|v| v["kind"] == "expression" && v["current"]["expression"] == json!([1., 0.]))
    );
    assert_eq!(p.algorithm_data[&'B']["tnsn"], 39.);
    assert_eq!(p.algorithm_data[&'A']["dcay"], 1.23456789123456);
    assert_eq!(p.algorithm_data[&'A']["diff_end_exp"], 0.25);
    assert_eq!(p.algorithm_data[&'A']["mmix"], 16.);
    assert!(changed.program.effects[1].assignments[0] == base.program.effects[1].assignments[0]);
    let repeat = lib.compile(
        changed.report["yaml"].as_str().unwrap().as_bytes(),
        Some(&edits),
    )?;
    assert!(repeat.program == changed.program);
    assert_eq!(repeat.report["native_changed"], false);
    assert_eq!(repeat.report["device_writes"], 0);
    let coverage = regression(&lib)?;
    assert_eq!(coverage["targets"], 9);
    assert_eq!(coverage["targets"], coverage["exact_reversals"]);
    assert_eq!(
        coverage["kinds"],
        json!(["expression", "hot_switch", "midi_cc"])
    );
    Ok(())
}

#[test]
fn supplemental_assignments_require_the_complete_legacy_profile_and_exact_mirrors() -> Result<()> {
    let profiles: Value =
        serde_json::from_str(include_str!("../comparison/native_controls/profiles.json"))?;
    for (name, label, target) in SUPPLEMENTAL.iter() {
        let profile = &profiles["effects"][name];
        let mut payload = json!({"algorithm_name":name,"product_id":profile["product"],
            "version":profile["version"],"tsyn":false});
        for row in profile["controls"].as_array().unwrap() {
            if let Some(key) = row["saved"].as_str() {
                payload[key] = json!(0.5);
            }
        }
        let initial = match target.kind {
            Kind::HotSwitch => Assignment::Hot {
                hot_switch: 2,
                end: 0.125,
            },
            Kind::Expression => Assignment::Pedal {
                expression: [0.25, 0.75],
            },
            Kind::Midi => unreachable!(),
        };
        let fields = endpoints(target.key, &initial);
        for (key, value) in &fields {
            payload[key] = json!(value);
        }
        let mut library = sample()?;
        let mut example = library.examples.remove("Room").unwrap().remove(0);
        example.effect.code = serde_json::from_value(profile["code"].clone())?;
        example.effect.payload = Some(serde_json::to_vec(&payload)?);
        example.effect.assignments = vec![Record::from_mapping(
            &initial.resolve_binding(target, 'A')?,
        )?];
        let model = editable(name, 'A', &example.effect).unwrap();
        assert_eq!(model.len(), 1);
        let verified = example.effect.verified_assignments(name, 'A');
        let item = verified.values().next().unwrap();
        assert_eq!(item["control"], *label);
        assert_eq!(item["current"], json!(initial));
        assert!(example.effect.verified_assignments(name, 'B').is_empty());
        assert!(
            editable(name, 'B', &example.effect)
                .unwrap_or_default()
                .is_empty()
        );
        let change = [Adjustment {
            at: "a.assignments".into(),
            control: (*label).into(),
            value: model[label].alternate(),
            scene: None,
        }];
        let original = example.effect.clone();
        library.examples.insert((*name).to_owned(), vec![example]);
        let doc = serde_json::to_vec(&json!({"format":draft::FORMAT,"version":1,"name":"Test",
            "a":{"algorithm":name}}))?;
        let changed = library.compile(&doc, Some(&change))?;
        assert_eq!(changed.report["changed_assignments"], json!([1, 0]));
        let yaml = changed.report["yaml"].as_str().unwrap().as_bytes();
        let repeated = library.compile(yaml, Some(&change))?;
        assert!(repeated.program == changed.program);
        assert_eq!(repeated.report["native_changed"], false);
        let mut reverse = change;
        reverse[0].value = serde_json::to_value(&initial)?;
        assert!(library.compile(yaml, Some(&reverse))?.program.effects[0] == original);
        assert!(draft::draft(yaml, None, None, false).is_err());
        for issue in [
            "header",
            "duplicate",
            "mirrors",
            "product",
            "tempo",
            "version",
        ] {
            let mut wrong = original.clone();
            let mut bad = payload.clone();
            match issue {
                "header" => wrong.assignments[0].data[4] ^= 1,
                "duplicate" => wrong.assignments.push(wrong.assignments[0].clone()),
                "mirrors" => bad[&fields[0].0] = json!(0.875),
                "product" => bad["product_id"] = "other".into(),
                "tempo" => bad["tsyn"] = true.into(),
                _ => bad["version"] = "other".into(),
            }
            wrong.payload = Some(serde_json::to_vec(&bad)?);
            assert!(
                editable(name, 'A', &wrong).unwrap_or_default().is_empty(),
                "{name} {issue}"
            );
        }
    }
    Ok(())
}

#[test]
fn controller_mismatches_and_partial_groups_never_fall_back_to_another_source() -> Result<()> {
    let lib = sample()?;
    let pinned = lib.compile(PAIR, None)?;
    let yaml = pinned.report["yaml"].as_str().unwrap().as_bytes();
    let good = json!({"at":"a.assignments","control":"Diffusion","value":{"expression":[0.1,0.8]}});
    for bad in [
        json!({"at":"a.assignments","control":"Mix","value":{"midi_cc":22,"range":[0,1]}}),
        json!({"at":"a.assignments","control":"Mix","value":{"midi_cc":21,"range":[-1,0]}}),
        json!({"at":"a.assignments","control":"Decay","value":{"hot_switch":1,"end":0.1}}),
        json!({"at":"a.assignments","control":"Decay","value":{"hot_switch":2,"end":1e-80}}),
        json!({"at":"a.assignments","control":"Decay","value":{"expression":[0,1]}}),
        json!({"at":"b.assignments","control":"Mix","value":{"midi_cc":21,"range":[0,1]}}),
        json!({"at":"A","control":"Diffusion","value":21}),
        good.clone(),
    ] {
        let list = Adjustment::parse_list(&serde_json::to_vec(&json!([good, bad]))?)?;
        assert!(lib.compile(yaml, Some(&list)).is_err());
        assert!(lib.compile(yaml, None)?.program == pinned.program);
    }
    let list = Adjustment::parse_list(&serde_json::to_vec(&json!([good]))?)?;
    let edited = lib.compile(yaml, Some(&list))?;
    let remove = Adjustment::parse_list(
        br#"[{"at":"a.assignments","control":"Diffusion","value":{"remove":true}}]"#,
    )?;
    assert!(
        lib.compile(
            edited.report["yaml"].as_str().unwrap().as_bytes(),
            Some(&remove)
        )
        .is_err()
    );
    let valid = &lib.examples["Room"][0].effect;
    for issue in [
        "missing",
        "duplicate",
        "header",
        "range",
        "unlinked",
        "wrong_code",
        "tempo",
        "extra",
        "integer_knob",
        "escaped_knob",
    ] {
        let mut modified = valid.clone();
        let mapping = modified
            .assignments
            .iter()
            .position(|r| r.target == "tjknobs-knob2")
            .unwrap();
        match issue {
            "missing" => {
                modified.assignments.remove(mapping);
            }
            "duplicate" => modified
                .assignments
                .push(modified.assignments[mapping].clone()),
            "header" => modified.assignments[mapping].data[4] = 1,
            "range" => modified.assignments[mapping].data[24] ^= 1,
            "wrong_code" => modified.code += 1,
            "tempo" => modified.properties.get_mut(&4).unwrap().scalar = PropertyValue::Integer(1),
            "escaped_knob" => {
                let raw = modified.payload.as_mut().unwrap();
                *raw = std::str::from_utf8(raw)?
                    .replace(r#""diff""#, r#""d\u0069ff""#)
                    .into_bytes();
            }
            _ => {
                let raw = modified.payload.as_mut().unwrap();
                let mut fields = Buffer::algorithm(raw)?;
                if issue == "extra" {
                    fields.insert("diff_hot_switch".into(), json!(0.1));
                } else if issue == "integer_knob" {
                    fields.insert("diff".into(), json!(20));
                } else {
                    fields.remove("diff_end_exp");
                }
                *raw = serde_json::to_vec(&fields)?;
            }
        }
        let request: Bank = serde_json::from_value(
            json!({"algorithm":"Room","assignments":{"Diffusion":{"expression":[0,1]}}}),
        )?;
        let before = modified.clone();
        assert!(replace(&mut modified, 'A', &request).is_err(), "{issue}");
        assert!(modified == before);
    }
    Ok(())
}
