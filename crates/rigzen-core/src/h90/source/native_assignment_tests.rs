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
fn controller_mismatches_and_partial_groups_never_fall_back_to_another_source() -> Result<()> {
    let lib = sample()?;
    let pinned = lib.compile(PAIR, None)?;
    let yaml = pinned.report["yaml"].as_str().unwrap().as_bytes();
    let good = json!({"at":"a.assignments","control":"Diffusion","value":{"expression":[0.1,0.8]}});
    for bad in [
        json!({"at":"a.assignments","control":"Mix","value":{"midi_cc":22,"range":[0,1]}}),
        json!({"at":"a.assignments","control":"Mix","value":{"midi_cc":21,"range":[-1,0]}}),
        json!({"at":"a.assignments","control":"Decay","value":{"hot_switch":1,"end":0.1}}),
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
