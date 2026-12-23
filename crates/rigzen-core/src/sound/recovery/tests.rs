use super::*;

#[test]
fn recovery_reads_both_roles_and_preserves_the_original() -> Result<()> {
    let yaml = source::example_yaml()?;
    let sound = SoundDefinition::parse("test", yaml.as_bytes())?;
    let report = Review::default().sound(&sound)?;
    assert_eq!(report, Review::default().sound(&sound)?);
    assert_eq!(report["device_write_allowed"], false);
    assert_eq!(report["proposal"]["changes"], json!([]));
    let member = &report["manifest"]["members"]["test"];
    assert_eq!(member["qc"]["routing"][0]["input_port"], 1);
    assert_eq!(member["h90"]["sides"]["a"]["version"], "3");
    assert_eq!(member["manual_h90"]["sides"]["a"]["name"], "Room");
    assert_eq!(member["destination"]["manual_slot"], 12);
    Ok(())
}

fn changes(report: &Value, kind: &str) -> Vec<Value> {
    report["proposal"]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["kind"] == kind)
        .cloned()
        .collect()
}

#[test]
fn recovery_preserves_inherited_values_and_explicit_controls_separately() -> Result<()> {
    let mut target = device_profile::embedded("h90")?;
    let models = target.sections.get_mut("models").unwrap();
    models["algorithms"][0]["initial"]["size"] = json!(75);
    models["algorithms"][0]["initial"]["mmix"] = json!(33);
    models["settings"][0]["default"] = json!(90);
    let sound = SoundDefinition::parse("test", h90::tone::EXAMPLE.as_bytes())?;
    let original = sound.rebuild()?.files;
    let review = Review {
        h90_target: Some(&target),
        ..Review::default()
    };
    let report = review.sound(&sound)?;
    assert_eq!(changes(&report, "default").len(), 3);
    let pins = changes(&report, "pin_inherited_value");
    assert_eq!(pins.len(), 2);
    assert_eq!(pins[0]["at"], "members/test/a/controls/Size");
    assert_eq!(pins[0]["after"]["explicit_value"], 74);
    assert_eq!(pins[1]["after"]["explicit_value"], 100);
    assert_eq!(sound.rebuild()?.files, original);
    assert_ne!(
        Review::default().sound(&sound)?["review_sha256"],
        report["review_sha256"]
    );
    let expanded = source::Source::parse(h90::tone::EXAMPLE.as_bytes())?.json()?;
    let full = SoundDefinition::parse("test", &expanded)?;
    assert!(changes(&review.sound(&full)?, "pin_inherited_value").is_empty());
    Ok(())
}

#[test]
fn recovery_keeps_portable_h90_construction_and_assignment_requirements() -> Result<()> {
    let draft = h90::tone::EXAMPLE.replace("rigzen.h90", "rigzen.h90.draft");
    let resolved = h90::tone::resolve_program(draft.as_bytes(), None, false)?;
    let bytes = serde_json::to_vec(&resolved["definition"])?;
    let sound = SoundDefinition::parse("test", &bytes)?;
    let report = Review::default().sound(&sound)?;
    let h = &report["manifest"]["members"]["test"]["h90"];
    assert_eq!(h["construction"], "portable_program");
    assert_eq!(h["sides"]["a"]["product"], "com.eventide.h9.room");
    assert_eq!(h["sides"]["a"]["assignments"].as_array().unwrap().len(), 1);
    assert_eq!(h["sides"]["b"]["name"], "Thru");
    assert_eq!(
        report["manifest"]["devices"]["h90"]["construction"]["pairs"][0]["registered_layout"]["recipe"],
        "room_v3"
    );
    assert_eq!(report["device_writes"], 0);
    Ok(())
}

#[test]
fn recovery_reviews_whole_collection_and_unused_programs_once() -> Result<()> {
    let mut files = source::example()?.files;
    let mut index: Value = serde_json::from_slice(&files["collection.json"])?;
    files.insert("unused.yaml".into(), h90::tone::EXAMPLE.as_bytes().to_vec());
    index["programs"]
        .as_array_mut()
        .unwrap()
        .push(json!({"slot":23,"file":"unused.yaml"}));
    let bytes = serde_json::to_vec(&index)?;
    let mut target = device_profile::embedded("h90")?;
    target.sections.get_mut("models").unwrap()["algorithms"][0]["initial"]["size"] = json!(75);
    let review = Review {
        h90_target: Some(&target),
        ..Review::default()
    };
    let mut seen = BTreeSet::new();
    let report = review.collection(&bytes, |name| {
        assert!(seen.insert(name.to_owned()));
        Ok(files[name].clone())
    })?;
    assert_eq!(seen.len(), 4);
    assert_eq!(report["manifest"]["members"].as_object().unwrap().len(), 4);
    let table = &report["manifest"]["collection"];
    assert_eq!(table["programs"]["23"]["users"], json!([]));
    assert_eq!(table["programs"]["12"]["users"][0]["role"], "manual");
    assert_eq!(
        changes(&report, "pin_inherited_value")[0]["at"],
        "members/programs~123/a/controls/Size"
    );
    assert_eq!(report, review.collection(&bytes, |n| Ok(files[n].clone()))?);
    files.insert("unused.yaml".into(), b"invalid".to_vec());
    assert!(review.collection(&bytes, |n| Ok(files[n].clone())).is_err());
    Ok(())
}

#[test]
fn recovery_flags_unsupported_firmware_without_touching_the_source() -> Result<()> {
    let sound = SoundDefinition::parse("test", source::example_yaml()?.as_bytes())?;
    let mut next = device_profile::embedded("qc")?;
    next.firmware = "4.2.0".into();
    next.revision += 1;
    for section in next.sections.values_mut() {
        if let Some(firmware) = section.get_mut("firmware") {
            *firmware = json!("4.2.0");
        }
    }
    let layout = next.sections.get_mut("models").unwrap()["layouts"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|row| row["id"] == 16005)
        .unwrap();
    layout["controls"][0]["name"] = json!("OUTPUT");
    let report = Review {
        qc_target: Some(&next),
        ..Review::default()
    }
    .sound(&sound)?;
    assert!(
        report["blockers"]
            .to_string()
            .contains("Unsupported qc firmware 4.2.0")
    );
    assert_eq!(changes(&report, "rename")[0]["after"], "OUTPUT");
    assert_eq!(
        report["manifest"]["devices"]["qc"]["target"]["sha256"],
        next.sha256()
    );
    assert_eq!(report["device_write_allowed"], false);
    assert!(
        Review {
            h90_target: Some(&next),
            ..Review::default()
        }
        .sound(&sound)
        .is_err()
    );
    Ok(())
}

fn loader() -> Result<(qc::Catalog, SoundDefinition)> {
    let c = qc::Catalog::from_target(&qc::source::repository::tests::loader_catalog())?;
    let data = b"format: rigzen.tone\nversion: 1\nname: Test\nblocks: {R1C6: {id: 14000, assets: [First]}}\n";
    let sound = SoundDefinition::parse_with(
        "test",
        data,
        Inputs {
            qc_catalog: Some(&c),
            ..Inputs::default()
        },
    )?;
    Ok((c, sound))
}

#[test]
fn recovery_separates_asset_content_names_and_installability() -> Result<()> {
    let (c, sound) = loader()?;
    let first = json!({"kind":"capture_v1","name":"First","sha256":digest(b"sample"),"file":"captures/first.bin"});
    let second = json!({"kind":"capture_v1","name":"Second","sha256":digest(b"alternative"),"file":"captures/second.bin"});
    let manifest = json!({"format":"rigzen.assets","version":1,"assets":[first,second],
        "substitutions":[{"kind":"capture_v1","from":"First","to":"Second"}]});
    let data = serde_json::to_vec(&manifest)?;
    let review = |assets| {
        Review {
            catalog: Some(&c),
            assets,
            ..Review::default()
        }
        .sound(&sound)
    };
    assert!(Review::default().sound(&sound).is_err());
    assert_eq!(
        review(None)?["manifest"]["assets"]["required"][0]["archive_status"],
        "missing_manifest_entry"
    );
    for (content, status) in [
        (None, "file_missing"),
        (Some(b"".as_slice()), "empty_file"),
        (Some(b"wrong".as_slice()), "checksum_mismatch"),
        (Some(b"sample".as_slice()), "verified"),
    ] {
        let assets = Assets::verify(&data, |path| {
            Ok(if path == "captures/first.bin" {
                content
            } else {
                Some(b"alternative".as_slice())
            })
        })?;
        let report = Review {
            catalog: Some(&c),
            assets: Some(&assets),
            ..Review::default()
        }
        .sound(&sound)?;
        let asset = &report["manifest"]["assets"]["required"][0];
        assert_eq!(asset["kind"], "capture_v1");
        assert_eq!(asset["archive_status"], status);
        assert_eq!(asset["installed_content_verified"], false);
        assert_eq!(report["manifest"]["assets"]["reinstall_supported"], false);
        assert_eq!(
            changes(&report, "asset_substitution")[0]["after"]["name"],
            "Second"
        );
        assert_eq!(
            report["manifest"]["members"]["test"]["qc"]["blocks"]["R1C6"]["assets"][0]["name"],
            "First"
        );
        assert!(!report.to_string().contains("captures/first.bin"));
        assert_eq!(report["device_write_allowed"], false);
    }
    Ok(())
}

#[test]
fn recovery_rejects_unsafe_or_inconsistent_manifests_before_opening_files() -> Result<()> {
    let doc = json!({"format":"rigzen.assets","version":1,
        "assets":[{"kind":"ir","name":"Cab","sha256":digest(b"a"),"file":"ir/cab.wav"}]});
    let rejects = |v: &Value| {
        assert!(
            Assets::verify::<&[u8]>(&serde_json::to_vec(v).unwrap(), |_| panic!(
                "opened unchecked content"
            ))
            .is_err()
        );
    };
    for path in [
        "ir/../file",
        "ir/C:/abc",
        "ir/aux.wav",
        "ir/.",
        "captures/cab.wav",
        r"ir/a\b",
        "ir/CON.bin",
        "ir/a:stream",
    ] {
        let mut bad = doc.clone();
        bad["assets"][0]["file"] = json!(path);
        rejects(&bad);
    }
    let mut duplicate = doc.clone();
    duplicate["assets"]
        .as_array_mut()
        .unwrap()
        .push(doc["assets"][0].clone());
    rejects(&duplicate);
    let mut bad = doc.clone();
    bad["assets"][0]["sha256"] = json!("invalid");
    rejects(&bad);
    let mut unknown = doc.clone();
    unknown["substitutions"] = json!([{"kind":"ir","from":"Cab","to":"Missing"}]);
    rejects(&unknown);
    Ok(())
}

#[test]
fn recovery_ir_channels_are_ordered_and_capture_generations_do_not_alias() -> Result<()> {
    let xml = r#"<?xml version="1.0" ?><Models><Category id="29" name="Test">
      <Model id="29003" name="Dual example"><Parameter name="IR PATH" type="string"/><Parameter name="LEVEL" type="float"/><Parameter name="IR PATH" type="string"/><Parameter name="LEVEL" type="float"/></Model>
    </Category></Models>"#;
    let xml = xml.lines().map(str::trim).collect::<String>();
    let c = qc::Catalog::from_target(&qc::source::repository::tests::synthetic_repo(&xml))?;
    let raw = b"format: rigzen.tone\nversion: 1\nname: Pair\nblocks: {R1C2: {id: 29003, assets: [Right, Left]}}\n";
    let sound = SoundDefinition::parse_with(
        "ir",
        raw,
        Inputs {
            qc_catalog: Some(&c),
            ..Inputs::default()
        },
    )?;
    let doc = json!({"format":"rigzen.assets","version":1,"assets":[
        {"kind":"ir","name":"Right","file":"ir/a.wav","sha256":digest(b"right")},
        {"kind":"capture_v2","name":"First","file":"captures/b.bin","sha256":digest(b"right")}
    ]});
    let files = Assets::verify(&serde_json::to_vec(&doc)?, |_| {
        Ok(Some(b"right".as_slice()))
    })?;
    let report = Review {
        catalog: Some(&c),
        assets: Some(&files),
        ..Review::default()
    }
    .sound(&sound)?;
    let channels = &report["manifest"]["members"]["ir"]["qc"]["blocks"]["R1C2"]["assets"];
    assert_eq!(channels[0], json!({"kind":"ir","channel":1,"name":"Right"}));
    assert_eq!(channels[1]["name"], "Left");
    assert_eq!(
        report["manifest"]["assets"]["required"][1]["archive_status"],
        "verified"
    );
    let (catalog, other) = loader()?;
    let other = Review {
        catalog: Some(&catalog),
        assets: Some(&files),
        ..Review::default()
    }
    .sound(&other)?;
    assert_eq!(
        other["manifest"]["assets"]["required"][0]["archive_status"],
        "missing_manifest_entry"
    );
    Ok(())
}

#[test]
fn recovery_catches_inherited_plugins_units_scale_and_removed_models() -> Result<()> {
    let xml = r#"<?xml version="1.0" ?><Models><Category id="1" name="Test"><Model hidden="true" id="50101" name="Root" plugin_id="7" sku="9"><Parameter defaultValue="1" max="10" min="0" name="Level" type="float" units="dB"/></Model><Model clones="50101" id="50102" name="Tone"><Parameter defaultValue="10" max="100" min="0" name="Mix" type="float" units="%"/></Model></Category></Models>"#;
    let catalog =
        |s: &str| qc::Catalog::from_target(&qc::source::repository::tests::synthetic_repo(s));
    let old = catalog(xml)?;
    let next = catalog(
        &xml.replace("dB", "Hz")
            .replace("sku=\"9\"", "sku=\"11\"")
            .replace("max=\"10\"", "max=\"20\""),
    )?;
    let raw = b"format: rigzen.tone\nversion: 1\nname: Test\nblocks: {R1C1: {id: 50102}}\n";
    let sound = SoundDefinition::parse_with(
        "test",
        raw,
        Inputs {
            qc_catalog: Some(&old),
            ..Inputs::default()
        },
    )?;
    let report = Review {
        catalog: Some(&old),
        target_catalog: Some(&next),
        ..Review::default()
    }
    .sound(&sound)?;
    let model = &report["manifest"]["devices"]["qc"]["models"]["50102"];
    assert_eq!(model["catalog"]["plugin_dependencies"], json!([[7, 9]]));
    assert_eq!(model["target_plugin_dependencies"], json!([[7, 11]]));
    for kind in ["dependency", "unit", "scale"] {
        assert_eq!(changes(&report, kind).len(), 1, "{kind}");
    }
    assert!(!report["blockers"].as_array().unwrap().is_empty());
    let removed = catalog(&xml.replace("50102", "50103"))?;
    let report = Review {
        catalog: Some(&old),
        target_catalog: Some(&removed),
        ..Review::default()
    }
    .sound(&sound)?;
    assert_eq!(changes(&report, "removed")[0]["at"], "qc/catalog/50102");
    Ok(())
}
