use super::*;

fn inventory(device: &str) -> Result<Inventory> {
    let mut inv = Builder::new(None)?.finish()?;
    inv.header[device] = json!({"firmware":device_profile::embedded(device)?.firmware});
    inv.scopes.insert(device.into(), "synthetic".into());
    Ok(inv)
}

#[test]
fn matching_scope_only_and_no_grant_from_review() -> Result<()> {
    let mut inv = inventory("qc")?;
    inv.direct.device = Some("first".into());
    inv.direct.keys.insert((8, 0, false));
    inv.direct.keys.insert((8, 1, false));
    let prior = propose(&inv)?;
    inv.direct.keys.remove(&(8, 1, false));
    let pending = propose_qc(&inv, prior)?;
    assert_eq!(pending.summary()?["requires_offline"], true);
    let (report, approval) = evaluate(&inv, &pending)?;
    assert_eq!(report["passed"], 1);
    assert_eq!(report["qualified"], true);
    assert!(!direct("first", 8, 0, false));
    assert!(approval.direct.permits("first", (8, 0, false)));
    assert!(!approval.direct.permits("second", (8, 0, false)));
    assert!(!approval.direct.permits("first", (8, 0, true)));
    assert!(!approval.direct.permits("first", (8, 1, false)));
    assert_eq!(report["device_writes"], 0);
    assert_eq!(report["hardware_authorized"], false);
    inv.scopes.insert("qc".into(), "new".into());
    assert_ne!(
        report["review_sha256"],
        evaluate(&inv, &pending)?.0["review_sha256"]
    );
    inv.direct.keys.clear();
    let stale = evaluate(&inv, &pending)?.0;
    assert_eq!(stale["qualified"], false);
    assert!(stale.get("review_sha256").is_none());
    Ok(())
}

#[test]
fn no_partial_activation_or_unrelated_changes() -> Result<()> {
    let mut inv = inventory("qc")?;
    inv.direct.device = Some("first".into());
    inv.direct.keys.extend([(8, 0, false), (8, 0, true)]);
    let mut pending = propose(&inv)?;
    inv.direct.keys.remove(&(8, 0, true));
    let report = evaluate(&inv, &pending)?.0;
    assert_eq!(report["passed"], 1);
    assert_eq!(report["qualified"], false);
    inv.direct.keys.insert((8, 0, true));
    pending.sections.get_mut("models").unwrap()["layouts"][0]["controls"][0]["domain"]["max"] =
        json!(9);
    let report = evaluate(&inv, &pending)?.0;
    assert_eq!(report["other_bindings_reviewed"], false);
    assert!(report.get("review_sha256").is_none());
    pending.sections.get_mut("models").unwrap()["models"][0]["direct_trials"] =
        json!([{"index":0,"scene":false},{"index":0,"scene":false}]);
    assert!(pending.validate().is_err());
    inv.header["qc"]["firmware"] = json!("4.2.0");
    assert!(evaluate(&inv, &device_profile::embedded("qc")?).is_err());
    Ok(())
}

#[test]
fn exact_displays_need_the_original_reversal_and_selection() -> Result<()> {
    let mut inv = inventory("h90")?;
    let id = "h90/01/A/6/2";
    let points = json!([{"position":0.0,"display":"Off","value":0.0},{"position":0.25,"display":"25","value":25.0}]);
    let key = measured::key("clean", [0, 6, 2], &points).unwrap();
    for changed in [json!([points[0]]), json!([points[0], points[0]])] {
        assert!(measured::key("clean", [0, 6, 2], &changed).is_none());
    }
    assert_ne!(measured::key("stale", [0, 6, 2], &points).unwrap(), key);
    assert_ne!(measured::key("clean", [1, 6, 2], &points).unwrap(), key);
    let mut ambiguous = points.clone();
    ambiguous[1]["display"] = json!("Off");
    assert!(measured::key("clean", [0, 6, 2], &ambiguous).is_none());
    inv.scopes.insert(format!("h90/points/{id}"), key.clone());
    inv.rows.push(Row::new(
        id.into(),
        "h90_knob",
        "Octaver",
        "Oct-Fuzz Mix",
        Stages {
            live: Partial,
            reverse: Supported,
            ..Stages::default()
        },
        "native_roundtrip",
        json!({"mode":"measured_position","index":2,"reversal_method":"verified_pair",
            "exercise_replayed":true,"additional_history":false,"allowed_values":[0.,25.],
            "save_probe":"native_roundtrip"}),
    ));
    let mut prior = propose_for(&inv, "h90")?;
    prior
        .sections
        .get_mut("domains")
        .unwrap()
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|r| r["display_input"] != true)
        .unwrap()["display_input"] = true.into();
    let pending = measured::propose_from(&inv, prior)?;
    let (review, approval) = evaluate(&inv, &pending)?;
    assert_eq!(review["qualified"], true);
    assert!(approval.displays.contains(&key));
    assert_eq!(review["requested"], 1);
    inv.scopes.insert("h90/01".into(), "another history".into());
    assert_ne!(
        review["review_sha256"],
        evaluate(&inv, &pending)?.0["review_sha256"]
    );
    let mut bad = pending.clone();
    let row = bad
        .sections
        .get_mut("domains")
        .unwrap()
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|v| v["display_input"] == true)
        .unwrap();
    row["bounds"][1] = json!(99.9999999999);
    assert_ne!(evaluate(&inv, &bad)?.0["qualified"], true);
    let second = "h90/02/A/6/2";
    let other_key = measured::key("second", [0, 6, 2], &points).unwrap();
    inv.scopes
        .insert(format!("h90/points/{second}"), other_key.clone());
    inv.rows.push(Row::new(
        second.into(),
        "h90_knob",
        "Octaver",
        "Oct-Fuzz Mix",
        inv.rows[0].stages,
        "native_roundtrip",
        inv.rows[0].evidence.clone(),
    ));
    let (another, approved) = evaluate(&inv, &pending)?;
    assert_eq!(another["requested"], 2);
    assert!(approved.displays.contains(&key) && approved.displays.contains(&other_key));
    inv.rows.pop();
    inv.rows[0].evidence["additional_history"] = true.into();
    assert!(propose_for(&inv, "h90").is_err());
    assert_eq!(evaluate(&inv, &pending)?.0["qualified"], false);
    Ok(())
}

#[test]
fn scalar_requires_a_verified_independent_matching_curve() {
    let range = crate::qc::catalog::range(8, 0).unwrap();
    let mut row = Row::new(
        "qc/8/parameter/0".into(),
        "qc_parameter",
        "Drive",
        range.name,
        Stages {
            live: Supported,
            reverse: Supported,
            ..Stages::default()
        },
        "shared_only",
        json!({"session_key":true,"working_trial":true,"min":range.min,"max":range.max,
            "unit":range.unit,"label":range.name,"domain":"continuous","type":"float","sidechain":false}),
    );
    assert!(reversible(&row, range));
    for key in [
        "requires",
        "requires_one_of",
        "requires_all",
        "group",
        "sidechain",
        "max",
        "type",
        "unit",
        "working_trial",
    ] {
        let old = row.evidence[key].clone();
        row.evidence[key] = json!("changed");
        assert!(!reversible(&row, range), "{key}");
        row.evidence[key] = old;
    }
    row.stages.reverse = Unverified;
    assert!(!reversible(&row, range));
}

#[test]
fn h90_direct_object_requires_an_independent_domain_and_exact_roundtrip() -> Result<()> {
    let mut inv = inventory("h90")?;
    let candidate = device_profile::embedded("h90")?;
    let d = &candidate.sections["domains"][0];
    let name = d["algorithm"].as_str().unwrap();
    let label = d["label"].as_str().unwrap();
    inv.rows.push(Row::new(
        "h90/01/A/6/0".into(),
        "h90_knob",
        name,
        label,
        Stages {
            live: Supported,
            reverse: Supported,
            ..Stages::default()
        },
        "native_roundtrip",
        json!({"exercise_replayed":true,"save_probe":"native_roundtrip","mode":"float",
           "min":d["min"],"max":d["max"],"unit":d["unit"],"step":d["step"],"index":d["index"]}),
    ));
    let mut previous = candidate.clone();
    previous.sections.get_mut("native_controls").unwrap()[name]["objects"]
        .as_object_mut()
        .unwrap()
        .remove(label)
        .unwrap();
    let check = |inv: &Inventory, base: &DeviceProfile, expected: bool| -> Result<()> {
        let mut remaining = candidate.clone();
        let mut cases = Vec::new();
        object::check(inv, base, &mut remaining, &mut cases)?;
        assert_eq!(cases.len(), 1);
        assert_eq!(cases[0]["passed"], expected, "{cases:?}");
        assert!(remaining.reviewed_bindings(base));
        Ok(())
    };
    check(&inv, &previous, true)?;
    let mut prior_domain = candidate.clone();
    prior_domain
        .sections
        .get_mut("domains")
        .unwrap()
        .as_array_mut()
        .unwrap()
        .remove(0);
    check(&inv, &prior_domain, true)?;
    let mut no_reference = prior_domain.clone();
    no_reference
        .sections
        .get_mut("domains")
        .unwrap()
        .as_array_mut()
        .unwrap()
        .retain(|other| other["label"] != d["label"]);
    let mut remaining = no_reference.clone();
    remaining
        .sections
        .get_mut("domains")
        .unwrap()
        .as_array_mut()
        .unwrap()
        .push(d.clone());
    let mut cases = Vec::new();
    object::check(&inv, &no_reference, &mut remaining, &mut cases)?;
    assert_eq!(cases[0]["reason"], "incompatible_binding");
    for (key, changed) in [
        ("activation", json!({"active":true})),
        ("assignment_count", json!(1)),
        ("dependent_label", json!("other")),
        ("save_restriction", json!("linked")),
        ("index", json!(99)),
        ("step", json!(1)),
        ("allowed_values", json!([0., 1.])),
    ] {
        let old = inv.rows[0].evidence[key].clone();
        inv.rows[0].evidence[key] = changed;
        check(&inv, &previous, false)?;
        inv.rows[0].evidence[key] = old;
    }
    inv.rows[0].evidence["save_probe"] = json!("no_native_field");
    check(&inv, &previous, false)?;
    inv.rows[0].evidence["save_probe"] = json!("native_roundtrip");
    inv.rows[0].stages.reverse = Unverified;
    check(&inv, &prior_domain, false)?;
    Ok(())
}
