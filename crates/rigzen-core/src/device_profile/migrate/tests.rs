use super::*;
use crate::{device_profile::embedded, h90, qc::source::repository::tests::synthetic_repo, tone};

fn versions(device: &str) -> Result<(DeviceProfile, DeviceProfile)> {
    let from = embedded(device)?;
    let mut to = from.clone();
    to.revision += 1;
    Ok((from, to))
}

fn models(profile: &mut DeviceProfile) -> &mut Value {
    profile.sections.get_mut("models").unwrap()
}

fn review(from: &DeviceProfile, to: &DeviceProfile, rule: Value) -> Value {
    json!({"format":"rigzen.tone-migration","version":1,"from_sha256":from.sha256(),
        "to_sha256":to.sha256(),"models":[rule]})
}

#[test]
fn same_settings_are_repeatable_with_either_serialization() -> Result<()> {
    for (device, yaml) in [("qc", tone::EXAMPLE), ("h90", h90::tone::EXAMPLE)] {
        let (from, to) = versions(device)?;
        let doc: Value = change_document(yaml.as_bytes())?;
        let checked = preview(&from, &to, yaml.as_bytes(), None, None)?;
        assert_eq!(checked["status"], "unchanged");
        assert_eq!(checked["definition"], doc);
        assert_eq!(checked["device_writes"], 0);
        assert_eq!(checked["hardware_verified"], false);
        assert_eq!(
            checked,
            preview(&from, &to, &serde_json::to_vec(&doc)?, None, None)?
        );
        assert_eq!(
            checked,
            preview(
                &from,
                &to,
                checked["yaml"].as_str().unwrap().as_bytes(),
                None,
                None
            )?
        );
    }
    Ok(())
}

#[test]
fn qc_rename_preserves_scene_precision_and_reverses() -> Result<()> {
    let (from, mut to) = versions("qc")?;
    let layout = models(&mut to)["layouts"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|l| l["id"] == 16005)
        .unwrap();
    layout["controls"][0]["name"] = "OUTPUT".into();
    let before = json!({"format":"rigzen.tone","version":1,"name":"Demo","scenes":{"B":"Soft"},
        "blocks":{"R1C1":{"id":16005,"model":"Gain","controls":{
            "LEVEL (dB)":{"A":-2.123456789123,"B":-4},"PAN":0.2}}}});
    let rule = json!({"from":16005,"to":16005,"controls":{"LEVEL (dB)":"OUTPUT (dB)"}});
    let mut mapping = review(&from, &to, rule);
    let run = |doc: &Value, map: Option<&Value>| -> Result<_> {
        preview(
            &from,
            &to,
            &serde_json::to_vec(doc)?,
            map.map(serde_json::to_vec).transpose()?.as_deref(),
            None,
        )
    };
    assert!(run(&before, None).is_err());
    let report = run(&before, Some(&mapping))?;
    assert_eq!(report["status"], "ready");
    let controls = &report["definition"]["blocks"]["R1C1"]["controls"];
    assert_eq!(
        controls["OUTPUT (dB)"],
        before["blocks"]["R1C1"]["controls"]["LEVEL (dB)"]
    );
    let reverse = review(
        &to,
        &from,
        json!({"from":16005,"to":16005,"controls":{"OUTPUT (dB)":"LEVEL (dB)"}}),
    );
    assert_eq!(
        preview(
            &to,
            &from,
            report["yaml"].as_str().unwrap().as_bytes(),
            Some(&serde_json::to_vec(&reverse)?),
            None
        )?["definition"],
        before
    );

    let mut invalid = before.clone();
    invalid["blocks"]["R1C1"]["controls"]["OUTPUT (dB)"] = 0.into();
    assert!(run(&invalid, Some(&mapping)).is_err());
    mapping["models"][0]["controls"]["LEVEL (dB)"] = "PAN".into();
    assert!(run(&before, Some(&mapping)).is_err());
    mapping["to_sha256"] = from.sha256().into();
    assert!(run(&before, Some(&mapping)).is_err());
    Ok(())
}

fn declarations(xml: &str, release: &str) -> Result<Catalog> {
    let xml = format!(
        r#"<?xml version="1.0" ?><Models><Category id="1" name="Synthetic">{xml}</Category></Models>"#
    );
    Catalog::import(&synthetic_repo(&xml), release)
}

const SOURCE: &str = concat!(
    r#"<Model hidden="true" id="50101" name="Root" plugin_id="7" sku="9">"#,
    r#"<Parameter defaultValue="1" max="10" min="0" name="Level" type="float" units="dB"/></Model>"#,
    r#"<Model clones="50101" id="50102" name="Tone"><Parameter defaultValue="10" max="100" min="0" name="Mix" type="float" units="%"/></Model>"#,
);

#[test]
fn qc_rebinds_inherited_keys_and_catalog_checksums_without_authorizing_a_release() -> Result<()> {
    let (from, mut to) = versions("qc")?;
    to.firmware = "4.2.0".to_string();
    for section in to.sections.values_mut() {
        if let Some(firmware) = section.get_mut("firmware") {
            *firmware = json!("4.2.0");
        }
    }
    let old = declarations(SOURCE, &from.firmware)?;
    let next = SOURCE
        .replace("50102", "50103")
        .replace("Level", "Volume")
        .replace("Tone", "Clean");
    let new = declarations(&next, &to.firmware)?;
    let mut map = review(
        &from,
        &to,
        json!({"from":50102,"to":50103,"controls":{"Level (dB)":"Volume (dB)"}}),
    );
    map["from_catalog_sha256"] = old.draft_sha().into();
    map["to_catalog_sha256"] = new.draft_sha().into();
    let original = json!({"format":"rigzen.tone","version":1,"name":"Test","catalog_sha256":old.draft_sha(),
        "blocks":{"R1C2":{"id":50102,"model":"Tone","controls":{"Level (dB)":3.25,"Mix (%)":18}}}});
    let run = |doc: &Value, mapping: &Value| -> Result<_> {
        preview(
            &from,
            &to,
            &serde_json::to_vec(doc)?,
            Some(&serde_json::to_vec(mapping)?),
            Some((&old.encode()?, &new.encode()?)),
        )
    };
    let report = run(&original, &map)?;
    let after = &report["definition"];
    assert_eq!(after["catalog_sha256"], new.draft_sha());
    assert_eq!(
        after["blocks"]["R1C2"],
        json!({"id":50103,"model":"Clean","controls":{"Volume (dB)":3.25,"Mix (%)":18}})
    );
    assert_eq!(report["device_write_allowed"], false);
    assert!(tone::Draft::parse(&serde_json::to_vec(after)?, &new).is_err());
    assert!(run(after, &map).is_err());
    let twice = preview(
        &to,
        &to,
        &serde_json::to_vec(after)?,
        None,
        Some((&new.encode()?, &new.encode()?)),
    )?;
    assert_eq!(twice["status"], "unchanged");
    assert_eq!(twice["definition"], *after);
    map["to_catalog_sha256"] = old.draft_sha().into();
    assert!(run(&original, &map).is_err());
    Ok(())
}

#[test]
fn qc_never_invents_insertion_values_or_drops_a_dependency() -> Result<()> {
    let (from, to) = versions("qc")?;
    let old = declarations(SOURCE, &from.firmware)?.encode()?;
    let run = |xml: &str, controls: Value| -> Result<_> {
        let doc = json!({"format":"rigzen.tone","version":1,"name":"Demo","blocks":{"R1C1":{"id":50102,"controls":controls}}});
        let target = declarations(xml, &to.firmware)?.encode()?;
        preview(
            &from,
            &to,
            &serde_json::to_vec(&doc)?,
            None,
            Some((&old, &target)),
        )
    };
    let defaults = SOURCE.replace(r#"defaultValue="1""#, r#"defaultValue="2""#);
    assert!(run(&defaults, json!({})).is_err());
    let explicit = json!({"Level (dB)":2.5});
    let checked = run(&defaults, explicit.clone())?;
    assert_eq!(checked["changes"][0]["kind"], "explicit_override");
    assert_eq!(
        checked["definition"]["blocks"]["R1C1"]["controls"],
        explicit
    );
    for unsupported in [
        SOURCE.replace(r#"sku="9""#, r#"sku="10""#),
        SOURCE.replace("dB", "Hz"),
        SOURCE.replace(r#"max="10""#, r#"max="11""#),
    ] {
        assert!(run(&unsupported, explicit.clone()).is_err());
    }
    Ok(())
}

#[test]
fn h90_preserves_program_defaults_and_leaves_working_overrides_sparse() -> Result<()> {
    let (from, mut to) = versions("h90")?;
    let book = models(&mut to);
    book["algorithms"][0]["working_mix_trial"]["verified_percent"] = json!([]);
    book["algorithms"][0]["initial"]["size"] = 75.into();
    book["algorithms"][0]["initial"]["mmix"] = 33.into();
    book["settings"][0]["default"] = 90.into();
    let checked = preview(&from, &to, h90::tone::EXAMPLE.as_bytes(), None, None)?;
    let program = &checked["definition"];
    assert_eq!(
        program["a"]["controls"],
        json!({"Mix":24,"Decay":1.5,"Size":74})
    );
    assert_eq!(program["program"]["mix_percent"], 100);
    assert_eq!(checked["changes"].as_array().unwrap().len(), 3);
    let repeat = preview(&from, &to, &serde_json::to_vec(program)?, None, None)?;
    assert_eq!(repeat["status"], "unchanged");
    assert_eq!(repeat["definition"], *program);
    let working = preview(&from, &to, h90::tone::WORKING.as_bytes(), None, None)?;
    assert_eq!(working["status"], "unchanged");
    assert!(working["changes"].as_array().unwrap().is_empty());
    models(&mut to)["settings"][1]["default"] = 1.into();
    assert!(preview(&from, &to, h90::tone::EXAMPLE.as_bytes(), None, None).is_err());
    Ok(())
}

#[test]
fn h90_aliases_and_assignment_targets_move_together() -> Result<()> {
    let (from, mut to) = versions("h90")?;
    models(&mut to)["algorithms"][0]["controls"][5]["name"] = "Spread".into();
    let map = review(
        &from,
        &to,
        json!({"from":"Room","to":"Room","controls":{"Diffusion":"Spread"}}),
    );
    let mut doc: Value = change_document(h90::tone::EXAMPLE.as_bytes())?;
    doc["a"]["controls"]["Diffusion [diff]"] = 7.into();
    let run = |doc: &Value| -> Result<_> {
        preview(
            &from,
            &to,
            &serde_json::to_vec(doc)?,
            Some(&serde_json::to_vec(&map)?),
            None,
        )
    };
    let result = run(&doc)?;
    assert_eq!(result["definition"]["a"]["controls"]["Spread [diff]"], 7);
    assert_eq!(
        result["definition"]["a"]["assignments"]["Spread"],
        doc["a"]["assignments"]["Diffusion"]
    );
    doc["a"]["controls"]["diff"] = 8.into();
    assert!(run(&doc).is_err());
    doc["a"]["controls"].as_object_mut().unwrap().remove("diff");
    doc["a"]["assignments"]["Diffusion"]["expression"][1] = json!(2);
    assert!(run(&doc).is_err());
    Ok(())
}

#[test]
fn h90_drafts_require_matching_display_profiles_and_no_unverified_library_examples() -> Result<()> {
    let (from, mut to) = versions("h90")?;
    let mut doc = json!({"format":"rigzen.h90.draft","version":1,"name":"Pair","routing":"parallel",
        "a":{"algorithm":"Band Delay","controls":{"Delay A":250}},"b":{"algorithm":"Spring"}});
    let run = |doc: &Value, to: &DeviceProfile| -> Result<_> {
        preview(&from, to, &serde_json::to_vec(doc)?, None, None)
    };
    assert_eq!(run(&doc, &to)?["definition"], doc);
    doc["b"]["reference"] = 1.into();
    assert!(run(&doc, &to).is_err());
    doc["b"].as_object_mut().unwrap().remove("reference");
    to.sections.get_mut("display").unwrap()["Band Delay"]["controls"]["Delay A"]["max"] =
        2000.into();
    assert!(run(&doc, &to).is_err());
    Ok(())
}

#[test]
fn rejects_bad_source_or_mapping_before_export() -> Result<()> {
    let (from, to) = versions("qc")?;
    for invalid in [
        r#"{"format":"rigzen.tone","version":1,"name":"T","blocks":{"R1C1":{"id":46,"id":16005}}}"#,
        r#"{"format":"rigzen.tone","version":1,"name":"T","blocks":{"R1C1":{"id":16005,"controls":{"LEVEL (dB)":50}}}}"#,
        r#"{"format":"rigzen.tone","version":1,"name":"T","blocks":{"R1C1":{"id":16005,"command":"write"}}}"#,
        h90::tone::EXAMPLE,
    ] {
        assert!(preview(&from, &to, invalid.as_bytes(), None, None).is_err());
    }
    let stale = review(&from, &to, json!({"from":17,"to":18}));
    assert!(
        preview(
            &from,
            &to,
            tone::EXAMPLE.as_bytes(),
            Some(&serde_json::to_vec(&stale)?),
            None
        )
        .is_err()
    );
    assert!(
        preview(
            &from,
            &embedded("h90")?,
            tone::EXAMPLE.as_bytes(),
            None,
            None
        )
        .is_err()
    );
    Ok(())
}
