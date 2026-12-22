use super::*;

#[test]
fn embedded_is_the_canonical_external_profile() -> Result<()> {
    for device in DEVICES {
        let p = embedded(device)?;
        let pretty = serde_json::to_vec_pretty(&p)?;
        let obj = parse(&pretty)?;
        assert_eq!(obj, p);
        assert_eq!(
            obj.sha256(),
            parse(&serde_json::to_vec(&serde_json::to_value(&obj)?)?)?.sha256()
        );
        assert_eq!(obj.summary()?["requires_offline"], false);
        assert_eq!(
            schema(device)?["properties"]["sections"]["required"]
                .as_array()
                .unwrap()
                .len(),
            p.sections.len()
        );
        for (key, section_data) in &p.sections {
            assert_eq!(strict_json(section(device, key).as_bytes())?, *section_data);
        }
    }
    Ok(())
}

#[test]
fn malformed_or_ambiguous_input_never_becomes_a_profile() -> Result<()> {
    assert!(strict_json(br#"{"x":[{"field":0,"f\u0069eld":1}]}"#).is_err());
    assert!(parse(&[]).is_err());
    assert!(parse(&vec![b' '; crate::MAX_INPUT_BYTES + 1]).is_err());
    assert!(schema("all").is_err());
    let profile = embedded("qc")?;
    for (key, bad) in [
        ("format", json!("device")),
        ("version", json!(2)),
        ("firmware", json!("4.1.0-preview")),
        ("revision", json!(0)),
        ("device", json!("h90")),
        ("hardware_authorized", json!(true)),
    ] {
        let mut input = serde_json::to_value(&profile)?;
        input[key] = bad;
        assert!(parse(&serde_json::to_vec(&input)?).is_err(), "{key}");
    }
    let mut other = profile.clone();
    other.sections.insert("execute".into(), json!("script"));
    assert!(other.validate().is_err());
    other.sections.remove("models");
    assert!(other.validate().is_err());
    other.sections.remove("execute");
    assert!(other.validate().is_err());
    assert!(activate(vec![profile.clone(), profile]).is_err());
    Ok(())
}

#[test]
fn pending_release_never_changes_the_runtime_version() -> Result<()> {
    for (device, next) in [("qc", "4.2.0"), ("h90", "1.13.4.0"), ("h90", "2.0.4-beta")] {
        let mut input = embedded(device)?;
        let initial = input.sha256();
        input.firmware = next.to_owned();
        assert!(input.validate().is_err());
        for value in input.sections.values_mut() {
            if let Some(firmware) = value.get_mut("firmware") {
                *firmware = json!(next);
            }
        }
        let status = input.summary()?;
        assert_eq!(status["firmware"], next);
        assert_eq!(status["runtime_compatible"], false);
        assert_ne!(initial, input.sha256());
        assert!(input.require_current().is_err());
        assert!(activate(vec![input]).is_err());
        assert_eq!(current(device)?.sha256(), initial);
    }
    Ok(())
}

#[test]
fn only_declared_presentation_and_start_values_can_change_without_requalification() -> Result<()> {
    let mut q = embedded("qc")?;
    q.sections.get_mut("models").unwrap()["models"][0]["name"] = json!("Synthetic Drive");
    assert_eq!(q.summary()?["requires_offline"], false);
    q.sections.get_mut("models").unwrap()["layouts"][0]["controls"][0]["domain"]["max"] = json!(9);
    assert_eq!(q.summary()?["requires_offline"], true);
    let mut h = embedded("h90")?;
    h.sections.get_mut("models").unwrap()["algorithms"][0]["initial"]["mmix"] = json!(41);
    assert_eq!(h.summary()?["requires_offline"], false);
    h.sections.get_mut("domains").unwrap()[0]["max"] = json!(80);
    assert_eq!(h.summary()?["requires_offline"], true);
    h.sections.get_mut("models").unwrap()["algorithms"][0]["initial"]["mmix"] = json!(190);
    assert!(h.validate().is_err());
    Ok(())
}

#[test]
fn no_switch_after_first_read() -> Result<()> {
    let current = current("qc")?;
    assert!(activate(vec![current]).is_err());
    Ok(())
}
