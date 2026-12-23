use super::*;

fn row<'a>(report: &'a Value, id: &str) -> &'a Value {
    report["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == id)
        .unwrap()
}

#[test]
fn no_hardware_is_a_plan_of_declarations_only() -> Result<()> {
    let empty = Builder::new(None)?.finish()?;
    for device in ["qc", "h90"] {
        let profile = device_profile::current(device)?;
        let page = plan(&empty, &profile, None, Some(Query::default()))?;
        assert_eq!(page["inventory_available"], false);
        assert_eq!(page["counts"]["inventory_rows"], 0);
        assert_eq!(page["counts"]["verified_save_examples"], 0);
        assert_eq!(page["counts"]["verified_reversals"], 0);
        assert_eq!(page["counts"]["verified_recall_examples"], 0);
        assert_eq!(page["target"]["sha256"], profile.sha256());
        assert_eq!(page["cases"].as_array().unwrap().len(), 40);
        assert_eq!(page["next"], 40);
        assert_eq!(page["executable"], false);
        assert_eq!(page["listening_verified"], false);
        assert_eq!(page["device_writes"], 0);
        for case in page["cases"].as_array().unwrap() {
            assert_eq!(case["status"], "declaration_only");
            assert!(case["evidence"].is_null());
            assert_eq!(case["stages"]["live"], "unverified");
            assert_eq!(case["stages"]["save"], "unverified");
            assert!(case["next"]["blocker"].is_string());
        }
        assert!(
            plan(
                &empty,
                &profile,
                None,
                Some(Query {
                    state: Some("supported"),
                    ..Query::default()
                })
            )
            .is_err()
        );
        let mut other = profile.clone();
        other.revision += 1;
        assert!(plan(&empty, &other, None, None).is_err());
        let revised = plan(&empty, &profile, Some(&other), Some(Query::default()))?;
        assert_ne!(page["target"]["sha256"], revised["target"]["sha256"]);
        assert_eq!(page["cases"], revised["cases"]);
    }
    Ok(())
}

fn qc_fixture(scope: &str) -> Result<Inventory> {
    let mut b = Builder {
        qc: Some(json!({"firmware":crate::firmware::COROS})),
        ..Builder::default()
    };
    b.scopes.insert("qc".into(), scope.into());
    for model in [8, 10].into_iter().chain(100..116) {
        b.shared.push(model);
        b.rows.push(Row::new(
            format!("qc/{model}/bypass"),
            "qc_bypass",
            "Synthetic",
            "Bypass",
            Stages {
                live: Unsupported,
                ..Stages::default()
            },
            "shared_trial_available",
            json!({"ordinary_model":true}),
        ));
    }
    b.rows.push(Row::new(
        "qc/8/parameter/0".into(),
        "qc_parameter",
        "Synthetic",
        "GAIN",
        Stages {
            live: Supported,
            reverse: Supported,
            ..Stages::default()
        },
        "shared_only",
        json!({"index":0,"working_trial":true}),
    ));
    b.finish()
}

#[test]
fn qc_queues_keep_checked_order_and_invalidate_only_dependent_models() -> Result<()> {
    let scope = "synthetic private scope";
    let inv = qc_fixture(scope)?;
    let other = qc_fixture("different scope")?;
    assert_eq!(serde_json::to_vec(&inv)?, serde_json::to_vec(&other)?);
    let profile = device_profile::current("qc")?;
    let get = |inv: &Inventory, target: Option<&DeviceProfile>| {
        plan(
            inv,
            &profile,
            target,
            Some(Query {
                kind: Some("qc_bypass"),
                ..Query::default()
            }),
        )
    };
    let baseline = get(&inv, None)?;
    assert!(!baseline.to_string().contains(scope));
    assert_eq!(
        baseline["queue"]["qc_shared_bypass"],
        inv.header["queue"]["qc_shared_bypass"]
    );
    assert_eq!(
        baseline["queue"]["qc_shared_bypass"][0]
            .as_array()
            .unwrap()
            .len(),
        16
    );
    let key = "qc/8/bypass";
    assert_ne!(
        row(&baseline, key)["case_id"],
        row(&get(&other, None)?, key)["case_id"]
    );
    let mut revision = profile.clone();
    revision.sections.get_mut("models").unwrap()["models"][0]["name"] = json!("Synthetic name");
    let result = get(&inv, Some(&revision))?;
    let changed = row(&result, key);
    assert_eq!(changed["status"], "recheck_required");
    assert_eq!(changed["case_id"], row(&baseline, key)["case_id"]);
    assert_eq!(
        changed["prior_scope_sha256"],
        row(&baseline, key)["scope_sha256"]
    );
    assert_ne!(changed["scope_sha256"], changed["prior_scope_sha256"]);
    assert_eq!(row(&result, "qc/10/bypass"), row(&baseline, "qc/10/bypass"));
    assert_eq!(result["queue"]["qc_shared_bypass"][0][0], 10);
    assert_eq!(baseline["counts"]["verified_reversals"], 1);
    assert_eq!(result["counts"]["verified_reversals"], 0);
    assert_eq!(result["counts"]["recheck_required"], 2);
    revision.firmware = "4.1.1".into();
    for section in revision
        .sections
        .values_mut()
        .filter(|s| s.get("firmware").is_some())
    {
        section["firmware"] = json!(revision.firmware);
    }
    let pending = get(&inv, Some(&revision))?;
    assert_eq!(
        pending["counts"]["recheck_required"],
        pending["counts"]["inventory_rows"]
    );
    assert_eq!(pending["queue"]["qc_shared_bypass"], json!([]));
    assert!(get(&inv, Some(&device_profile::current("h90")?)).is_err());
    Ok(())
}

#[test]
fn h90_selection_reversal_probe_and_failed_recall_are_separate() -> Result<()> {
    let mut b = Builder {
        h90: Some(json!({"firmware":crate::firmware::H90})),
        ..Builder::default()
    };
    b.scopes
        .insert("h90/01".into(), "synthetic selection".into());
    b.scopes
        .insert("h90/saved/01".into(), "synthetic receipt".into());
    let observed = json!({
        "selection_id":"synthetic selection","device_writes":0,
        "knobs":{"editable":2,"read_only":1},
        "controls":[
            {"algorithm":"Aggravate","side":"A","control":"Mix","address":[0,6,0],"save_probe":"native_roundtrip"},
            {"algorithm":"Aggravate","side":"A","control":"Fuzz","address":[0,6,1],"save_probe":"no_native_field"}
        ],
        "read_only_controls":[{"algorithm":"VocalShift","side":"B","control":"Quant Error","reason":"requires_selector",
            "address":[1,6,29],"exercise_only":{"value":10},"activation":{"control":"Quant","any_of":["on"],"active":false}}]
    });
    b.example(
        &observed,
        ["Aggravate", "VocalShift"],
        &BTreeMap::from([([0, 6, 0], ("verified_pair", false))]),
    )?;
    b.rows.push(Row::new(
        "h90/saved/01".into(),
        "h90_save",
        "Aggravate",
        "Edited effects",
        Stages {
            save: Supported,
            recall: Blocked,
            ..Stages::default()
        },
        "edited_target_difference",
        json!({"save_example":1,"full_recall":false}),
    ));
    let inv = b.finish()?;
    let reference = device_profile::current("h90")?;
    let before = plan(&inv, &reference, None, None)?;
    assert_eq!(before["counts"]["verified_reversals"], 1);
    assert_eq!(before["counts"]["offline_save_probes"], 1);
    assert_eq!(before["counts"]["verified_save_examples"], 1);
    assert_eq!(before["counts"]["verified_recall_examples"], 0);
    assert_eq!(before["counts"]["recall_differences"], 1);
    assert_eq!(row(&before, "h90/01/A/6/0")["stages"]["save"], "partial");
    assert_eq!(
        row(&before, "h90/01/A/6/0")["stages"]["recall"],
        "unverified"
    );
    assert_eq!(
        before["queue"]["h90"]["editable_without_reversal"],
        json!(["h90/01/A/6/1"])
    );
    let mut target = reference.clone();
    let domains = target
        .sections
        .get_mut("domains")
        .unwrap()
        .as_array_mut()
        .unwrap();
    let mix = domains
        .iter_mut()
        .find(|r| r["algorithm"] == "Aggravate" && r["index"] == 0)
        .unwrap();
    mix["max"] = json!(80.0);
    let after = plan(
        &inv,
        &reference,
        Some(&target),
        Some(Query {
            kind: Some("h90_knob"),
            ..Query::default()
        }),
    )?;
    assert_eq!(after["counts"]["verified_reversals"], 0);
    assert_eq!(after["counts"]["verified_save_examples"], 0);
    assert_eq!(
        after["queue"]["h90"]["editable_without_reversal"],
        json!([])
    );
    assert_eq!(
        after["queue"]["h90"]["exercise_only"],
        json!(["h90/01/B/6/29"])
    );
    let condition = row(&after, "h90/01/B/6/29");
    assert_eq!(condition["next"]["trial"], "selector_exercise_only");
    assert_eq!(condition["evidence"]["activation"]["control"], "Quant");
    assert_eq!(condition["stages"]["live"], "blocked");
    Ok(())
}

#[test]
fn new_models_reuse_declared_domains_without_inheriting_device_evidence() -> Result<()> {
    let inventory = Builder::new(None)?.finish()?;
    for family in ["qc", "h90"] {
        let baseline = device_profile::current(family)?;
        let mut target = baseline.clone();
        target.revision += 1;
        let data = target.sections.get_mut("models").unwrap();
        if family == "qc" {
            data["layouts"].as_array_mut().unwrap().push(json!({"id":991001,"controls":[
                {"name":"LEVEL","domain":{"kind":"continuous","min":-12,"max":12,"skew":1,"unit":"dB","step_size":0.5}}
            ]}));
            data["models"]
                .as_array_mut()
                .unwrap()
                .push(json!({"id":991002,"layout":991001,
                "role":"cell","name":"Synthetic Example"}));
        } else {
            let mut shape = data["algorithms"][0].clone();
            shape["code"] = json!(991003);
            shape["product"] = json!("org.example.synthetic");
            shape["name"] = json!("Synthetic Example");
            for field in ["working_mix_trial", "working_inputs"] {
                shape.as_object_mut().unwrap().remove(field);
            }
            data["algorithms"].as_array_mut().unwrap().push(shape);
        }
        let page = plan(
            &inventory,
            &baseline,
            Some(&target),
            Some(Query {
                search: Some("Synthetic Example"),
                ..Default::default()
            }),
        )?;
        let rows = page["cases"].as_array().unwrap();
        assert!(!rows.is_empty());
        assert!(rows.iter().all(|r| r["status"] == "declaration_only"
            && r["stages"]["live"] == "unverified"
            && r["stages"]["recall"] == "unverified"));
        assert_eq!(page["executable"], false);
    }
    Ok(())
}
