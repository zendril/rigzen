use super::*;
use crate::h90::assignments::performance_with;

#[path = "portable_assignment_tests.rs"]
mod portable_file;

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
        false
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
    let all = &coverage["by_example"];
    assert!(all["targets"].as_u64().unwrap() >= 9);
    assert!(all["removed"].as_u64().unwrap() >= 9);
    assert!(all["replaced"].as_u64().unwrap() >= 9);
    assert_eq!(all["unchanged_repeats"], all["exact_restorations"]);
    assert!(all["exact_restorations"].as_u64().unwrap() >= 18);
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
    for (name, label, target) in supplemental() {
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
        assert_eq!(item["control"], label);
        assert_eq!(item["current"], json!(initial));
        assert!(example.effect.verified_assignments(name, 'B').is_empty());
        assert!(
            editable(name, 'B', &example.effect)
                .unwrap_or_default()
                .is_empty()
        );
        let change = [Adjustment {
            at: "a.assignments".into(),
            control: label.into(),
            value: model[label].alternate(),
            scene: None,
        }];
        let original = example.effect.clone();
        library.examples.insert(name.to_owned(), vec![example]);
        let doc = serde_json::to_vec(&json!({"format":draft::FORMAT,"version":1,"name":"Test",
            "a":{"algorithm":name}}))?;
        if name == "Hall" && label == "High Level" {
            let pinned = library.compile(&doc, None)?;
            let options = library.summary(Some("Hall"));
            let available = &options["effects"]["Hall"]["choices"][0]["addable_assignments"]["Mix"];
            assert_eq!(available["kinds"], json!(["expression"]));
            let add = json!({"add":{"expression":[1,0.25]}});
            let mapped = change_mapping(&library, &pinned, "Mix", add.clone())?;
            assert_eq!(mapped.report["assignment_actions"][0]["added"], 1);
            assert_eq!(mapped.report["assignment_actions"][0]["preserved"], 1);
            assert!(
                mapped.program.effects[0]
                    .assignments
                    .starts_with(&original.assignments)
            );
            let data = Buffer::algorithm(mapped.program.effects[0].payload.as_deref().unwrap())?;
            assert_eq!(data["mmix_start_exp"], 1.);
            assert_eq!(data["mmix_end_exp"], 0.25);
            assert_eq!(data["mmix"], payload["mmix"]);
            let unchanged = change_mapping(&library, &mapped, "Mix", add)?;
            assert_eq!(unchanged.report["native_changed"], false);
            let back = change_mapping(&library, &mapped, "Mix", json!({"restore":true}))?;
            assert!(back.program == pinned.program);
            assert!(
                change_mapping(
                    &library,
                    &pinned,
                    "Mix",
                    json!({"add":{"hot_switch":2,"end":0.5}})
                )
                .is_err()
            );
        }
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
    let changed = lib.compile(
        edited.report["yaml"].as_str().unwrap().as_bytes(),
        Some(&remove),
    )?;
    assert_eq!(changed.report["assignment_actions"][0]["removed"], 1);
    assert_eq!(changed.report["preserved_assignments"][0], 2);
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

fn change_mapping(
    lib: &NativeLibrary,
    draft: &NativeDraft,
    label: &str,
    value: Value,
) -> Result<NativeDraft> {
    let edit = Adjustment {
        at: "a.assignments".into(),
        control: label.into(),
        value,
        scene: None,
    };
    lib.compile(
        draft.report["yaml"].as_str().unwrap().as_bytes(),
        Some(&[edit]),
    )
}

#[test]
fn assignment_restore_drops_only_the_override_enabled_by_removing_the_group() -> Result<()> {
    use crate::h90::source::tone::Tone;
    let previous: Tone = serde_json::from_value(json!({
        "format":"rigzen.h90.draft", "version":1,
        "a":{"algorithm":"Room","controls":{"Mix":20}},
        "b":{"algorithm":"Synthetic","reference":2,
             "assignments":{"Depth":{"remove_all":true},"Rate":{"remove":true}},
             "controls":{"Depth":14,"Rate":18,"Mix":50}}
    }))?;
    let edit: Vec<Adjustment> = serde_json::from_value(json!([
        {"at":"b.assignments","control":"Depth","value":{"restore":true}}
    ]))?;
    let next = previous.apply_edits(&edit)?;
    assert!(next.a == previous.a);
    let bank = next.b.as_ref().unwrap();
    assert_eq!(
        serde_json::to_value(&bank.controls)?,
        json!({"Rate":18.0,"Mix":50.0})
    );
    assert_eq!(
        serde_json::to_value(&bank.assignments)?,
        json!({
            "Depth":{"restore":true},"Rate":{"remove":true}
        })
    );
    assert!(next == next.apply_edits(&edit)?);
    Ok(())
}

#[test]
fn assignment_lifecycle_preserves_raw_neighbors_and_restores_the_pinned_example() -> Result<()> {
    for (label, request) in [
        ("Mix", json!({"midi_cc":21,"range":[0.25,0.5]})),
        ("Decay", json!({"hot_switch":2,"end":0.75})),
        ("Diffusion", json!({"expression":[1,0.25]})),
    ] {
        let mut lib = sample()?;
        let base = lib.compile(PAIR, None)?;
        let old = &base.program.effects[0];
        let target = editable("Room", 'A', old).unwrap().remove(label).unwrap();
        let mut unchanged = old.assignments.clone();
        unchanged.remove(target.index);
        let remove = json!({"remove":true});
        let add = json!({"add":request});
        let restore = json!({"restore":true});
        assert!(change_mapping(&lib, &base, label, add.clone()).is_err());
        let removed = change_mapping(&lib, &base, label, remove.clone())?;
        let clean = &removed.program.effects[0];
        assert!(unchanged == clean.assignments);
        assert!(removed.program.effects[1] == base.program.effects[1]);
        assert_eq!(removed.report["preserved_assignments"], json!([2, 2]));
        assert_eq!(removed.report["changed_assignments"], json!([1, 0]));
        assert_eq!(removed.report["assignment_actions"][0]["removed"], 1);
        assert_eq!(removed.report["assignment_actions"][0]["added"], 0);
        let mut expected = Buffer::algorithm(old.payload.as_deref().unwrap())?;
        for (key, _) in endpoints(target.target.key, &target.old) {
            expected.remove(&key);
        }
        assert_eq!(
            Buffer::algorithm(clean.payload.as_deref().unwrap())?,
            expected
        );
        let same = change_mapping(&lib, &removed, label, remove.clone())?;
        assert_eq!(same.report["changed"], false);
        assert_eq!(same.report["native_changed"], false);
        let back = change_mapping(&lib, &removed, label, restore.clone())?;
        assert!(base.program.offline()? == back.program.offline()?);
        assert!(back.report.get("assignment_actions").is_none());
        let edit = Adjustment {
            at: "A".into(),
            control: label.into(),
            value: json!(17),
            scene: None,
        };
        if label == "Diffusion" {
            assert!(
                lib.compile(
                    base.report["yaml"].as_str().unwrap().as_bytes(),
                    Some(std::slice::from_ref(&edit))
                )
                .is_err()
            );
            let unbound = lib.compile(
                removed.report["yaml"].as_str().unwrap().as_bytes(),
                Some(&[edit]),
            )?;
            assert_eq!(
                Buffer::algorithm(unbound.program.effects[0].payload.as_deref().unwrap())?["diff"],
                17.
            );
            let remapped = change_mapping(&lib, &unbound, label, restore.clone())?;
            assert!(remapped.program == base.program);
            assert!(
                remapped.report["definition"]["a"]["controls"]
                    .get(label)
                    .is_none()
            );
            let same = change_mapping(&lib, &remapped, label, restore.clone())?;
            assert_eq!(same.report["changed"], false);
            assert_eq!(same.report["native_changed"], false);
            let mut changes: Vec<Adjustment> = serde_json::from_value(json!([
                {"at":"A","control":"Diffusion","value":33},
                {"at":"a.assignments","control":"Diffusion","value":{"restore":true}}
            ]))?;
            let yaml = unbound.report["yaml"].as_str().unwrap().as_bytes();
            assert!(lib.compile(yaml, Some(&changes)).is_err());
            changes.reverse();
            assert!(lib.compile(yaml, Some(&changes)).is_err());
        }

        // A different, originally unassigned example admits an explicit add.
        lib.examples.get_mut("Room").unwrap()[0].effect = clean.clone();
        let blank = lib.compile(PAIR, None)?;
        assert!(change_mapping(&lib, &blank, label, remove).is_err());
        assert!(change_mapping(&lib, &blank, label, request.clone()).is_err());
        let summary = lib.summary(Some("Room"));
        assert_eq!(
            summary["effects"]["Room"]["choices"][0]["addable_assignments"][label]["add"],
            true
        );
        let added = change_mapping(&lib, &blank, label, add.clone())?;
        assert_eq!(added.report["assignment_actions"][0]["added"], 1);
        assert_eq!(added.report["assignment_actions"][0]["removed"], 0);
        assert_eq!(added.report["preserved_assignments"], json!([2, 2]));
        assert!(added.program.effects[0].assignments.starts_with(&unchanged));
        let seen = added.program.effects[0].verified_assignments("Room", 'A');
        assert!(seen.values().any(|v| v["control"] == label));
        let repeat = change_mapping(&lib, &added, label, add)?;
        assert_eq!(repeat.report["native_changed"], false);
        let reverted = change_mapping(&lib, &added, label, restore)?;
        assert!(reverted.program.offline()? == blank.program.offline()?);
    }
    Ok(())
}

#[test]
fn endpoint_splices_preserve_unrelated_formatting_and_fail_closed_on_hidden_mirrors() -> Result<()>
{
    for source in [
        r#"{"diff_end_exp": 0.5, "algorithm_name":"Room","untouched":1.2500}"#,
        r#"{"algorithm_name":"Room", "diff_end_exp":0.5,"untouched":1.2500}"#,
        r#"{"algorithm_name":"Room","untouched":1.2500, "diff_end_exp":0.5 }"#,
    ] {
        let mut raw = source.as_bytes().to_vec();
        mirror(&mut raw, "diff_end_exp", None)?;
        assert!(std::str::from_utf8(&raw)?.contains("1.2500"));
        mirror(&mut raw, "diff_end_exp", Some(0.75))?;
        let before = raw.clone();
        assert!(mirror(&mut raw, "diff_end_exp", Some(0.5)).is_err());
        assert_eq!(before, raw);
    }
    let mut lib = sample()?;
    let original = lib.compile(PAIR, None)?;
    let target = editable("Room", 'A', &original.program.effects[0])
        .unwrap()
        .remove("Diffusion")
        .unwrap();
    let effect = &mut lib.examples.get_mut("Room").unwrap()[0].effect;
    effect.assignments.remove(target.index);
    assert!(
        !vacant("Room", 'A', effect)
            .unwrap()
            .contains_key("Diffusion")
    );
    assert!(
        !editable("Room", 'A', effect)
            .unwrap()
            .contains_key("Diffusion")
    );
    Ok(())
}
