use super::super::tests::{files, layout};
use super::*;

fn review(layout: &Value, scope: Scope) -> Result<Value> {
    let mut source = files()?;
    plan(
        &serde_json::to_vec(layout)?,
        scope,
        &Inventory::simulated_empty(),
        &recovery::Review::default(),
        |name| source.remove(name).context("missing source"),
    )
}

#[test]
fn projected_definitions_have_total_classification_and_manual_checks_stay_unverified() -> Result<()>
{
    let mut cfg = layout();
    cfg["devices"]["qc"]["requirements"] = json!({"global_io":{"path":"Check input A"},"other":{"clock source":"Investigate before touring"}});
    cfg["devices"]["h90"]["requirements"] = json!({"global_midi":{"connection":"DIN"}});
    let original = review(&cfg, Scope::Rig)?;
    let data = &original["configuration_coverage"];
    assert_eq!(data["review_sha256"], original["review_sha256"]);
    assert_eq!(data["full_device_restore_complete"], false);
    assert_eq!(data["declared_sounds"], 4);
    assert_eq!(data["devices"]["qc"]["requirements"][0]["verified"], false);
    assert_eq!(
        data["devices"]["qc"]["requirements"][1]["classification"],
        "unknown"
    );
    assert_eq!(data["devices"]["h90"]["declared_mapping"]["channel"], 6);
    assert_eq!(
        data["devices"]["h90"]["declared_mapping"]["verified_on_device"],
        false
    );
    assert_eq!(
        data["devices"]["qc"]["areas"]["setlist_creation"]["classification"],
        "unsupported"
    );
    assert_eq!(
        data["devices"]["h90"]["areas"]["saved_contents"]["classification"],
        "inspectable_only"
    );
    for key in ["clean", "lead", "room", "spring"] {
        let definition = &data["members"][key]["definition"];
        assert_eq!(
            definition["classification"], "fully_managed",
            "{key} {}",
            definition["groups"]["other"]
        );
        assert!(definition["values"].as_u64().unwrap() > 0);
        assert_eq!(data["members"][key]["evidence"], "unverified");
    }
    let clean = &data["members"]["clean"];
    assert_eq!(clean["relationships"][0]["program_change"], 0);
    assert_eq!(clean["relationships"][1]["sends_midi"], false);
    assert!(
        clean["definition"]["groups"]["scenes"]["values"]
            .as_u64()
            .unwrap()
            > 8
    );
    let portable = &data["members"]["spring"]["definition"];
    assert_eq!(portable["inherits_global_kill_dry"]["program"], true);
    assert_eq!(portable["inherits_global_kill_dry"]["a"], true);
    assert_eq!(portable["inherits_global_kill_dry"]["b"], true);
    let before = &original["review_sha256"];
    cfg["devices"]["qc"]["requirements"]["global_io"]["path"] = json!("Check input B");
    let changed = review(&cfg, Scope::Rig)?;
    assert_ne!(before, &changed["review_sha256"]);
    assert_ne!(
        data["coverage_sha256"],
        changed["configuration_coverage"]["coverage_sha256"]
    );
    assert_eq!(
        data["members"]["clean"]["desired_settings_sha256"],
        changed["configuration_coverage"]["members"]["clean"]["desired_settings_sha256"]
    );
    Ok(())
}

#[test]
fn scopes_disclose_dependencies_without_leaking_an_unselected_devices_settings() -> Result<()> {
    let mut cfg = layout();
    cfg["devices"]["qc"]["requirements"] = json!({"global_io":{"output":"Synthetic cable"}});
    let report = review(&cfg, Scope::Device(Device::H90))?;
    let coverage = &report["configuration_coverage"];
    assert_eq!(coverage["selected_sounds"], 2);
    assert_eq!(coverage["full_layout_selected"], false);
    assert!(coverage["devices"].get("qc").is_none());
    assert!(!report.to_string().contains("Synthetic cable"));
    let qc = review(&cfg, Scope::Device(Device::Qc))?;
    assert_eq!(
        qc["configuration_coverage"]["devices"]["h90"]["verify_only"],
        true
    );
    assert_eq!(
        qc["configuration_coverage"]["members"]["room"]["verify_only"],
        true
    );
    let single = review(&cfg, Scope::Sound("lead".into()))?;
    assert_eq!(single["configuration_coverage"]["selected_sounds"], 2);
    assert!(
        single["configuration_coverage"]["members"]
            .get("spring")
            .is_none()
    );
    Ok(())
}

#[test]
fn manual_values_never_override_capability_or_supply_evidence() -> Result<()> {
    for bad in [
        json!({"global_io":{"mode":true}}),
        json!({"settings":{"a":"b"}}),
        json!({"preset":{"name":"foo"}}),
        json!({"global_midi":{"port":"a","Port":"b"}}),
        json!({"global_io":{"x":" "}}),
        json!({"firmware":{}}),
        json!({"other":{"status":{"verified":true}}}),
        json!({"saved_contents":{"matched":"true"}}),
        json!({"global_io":{"field":"a\nb"}}),
    ] {
        let mut cfg = layout();
        cfg["devices"]["qc"]["requirements"] = bad;
        let result = plan(
            &serde_json::to_vec(&cfg)?,
            Scope::Rig,
            &Inventory::simulated_empty(),
            &recovery::Review::default(),
            |_| panic!("read invalid layout"),
        );
        assert!(result.is_err());
    }
    Ok(())
}

#[test]
fn asset_checks_distinguish_named_drafts_pins_and_installed_content() -> Result<()> {
    let catalog = qc::Catalog::from_target(&qc::source::repository::tests::loader_catalog())?;
    let layout = json!({"format":"rigzen.deployment","version":1,"devices":{"qc":{"family":"quad-cortex"}},
        "presets":{"clean":{"source":"draft.yaml","setlist":"Example","position":0}}});
    let source=b"format: rigzen.tone\nversion: 1\nname: Test\nblocks: {R1C6: {id: 14000, assets: [First]}}\n";
    let manifest = json!({"format":"rigzen.assets","version":1,
        "assets":[{"kind":"capture_v1","name":"First","file":"captures/first.bin","sha256":digest(b"synthetic")}]});
    for (bytes, status) in [
        (b"synthetic".as_slice(), "verified"),
        (b"wrong".as_slice(), "checksum_mismatch"),
    ] {
        let assets =
            recovery::Assets::verify(&serde_json::to_vec(&manifest)?, |_| Ok(Some(bytes)))?;
        let inputs = recovery::Review {
            catalog: Some(&catalog),
            assets: Some(&assets),
            ..Default::default()
        };
        let report = plan(
            &serde_json::to_vec(&layout)?,
            Scope::Rig,
            &Inventory::simulated_empty(),
            &inputs,
            |_| Ok(source.to_vec()),
        )?;
        let data = &report["configuration_coverage"];
        let qc = &data["devices"]["qc"]["prerequisites"];
        assert_eq!(qc["asset_files"][0]["archive_status"], status);
        assert_eq!(qc["installed_asset_content_verified"], false);
        assert_eq!(
            data["members"]["clean"]["asset_loaders"][0]["logical_names"],
            json!(["First"])
        );
        assert_eq!(
            data["members"]["clean"]["definition"]["classification"],
            "unknown"
        );
        assert!(data["devices"].get("h90").is_none());
    }
    Ok(())
}

#[test]
fn asset_identity_needs_a_known_loader_and_all_channel_names() {
    let member = json!({"qc":{"blocks":{
        "R1C1":{"id":29003,"assets":[{"name":"Right"},{"name":"Left"}]},
        "R1C2":{"id":14000},
        "R1C3":{"id":999999,"assets":[{"name":"Unreviewed"}]},
        "R1C4":{"id":999998,"assets":[]}
    }}});
    let result = facts::loaders(&member);
    assert_eq!(result.len(), 3);
    assert_eq!(result[0]["logical_names"], json!(["Right", "Left"]));
    assert_eq!(result[0]["kind"], "ir");
    assert_eq!(result[0]["identity_known"], true);
    assert_eq!(result[1]["identity_known"], false);
    assert_eq!(result[2]["classification"], "unknown");
    assert!(
        result
            .iter()
            .all(|v| v["installed_content_verified"] == false)
    );
}

#[test]
fn partial_reconstruction_cannot_be_reported_as_fully_managed() -> Result<()> {
    let mut source = files()?;
    let (_, members, _) = resolve(
        &serde_json::to_vec(&layout())?,
        &Scope::Rig,
        &recovery::Review::default(),
        |name| source.remove(name).context("missing source"),
    )?;
    let member = members.iter().find(|m| m.key() == "clean").unwrap();
    let gaps = [&crate::sound::Requirement {
        status: crate::sound::Status::Partial,
        path: "/qc/rows".into(),
        reason: "Unverified model".into(),
    }];
    let result = fields::assess(member, &gaps)?;
    assert_eq!(result["classification"], "unknown");
    assert_eq!(result["requirements"], json!(gaps));
    Ok(())
}

#[test]
fn matrix_never_marks_hardware_as_managed() {
    let reference = capabilities(None);
    for rows in reference["devices"].as_object().unwrap().values() {
        for row in rows.as_object().unwrap().values() {
            if row["classification"] == "fully_managed" {
                assert!(row["boundary"] == "definition" || row["boundary"] == "layout");
            }
        }
    }
}
