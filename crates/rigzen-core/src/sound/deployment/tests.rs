use super::*;
use crate::{h90, source::Source};

pub(super) fn layout() -> Value {
    json!({"format":"rigzen.deployment","version":1,
        "devices":{"qc":{"family":"quad-cortex"},"h90":{"family":"h90","channel":6,"first_pc":0}},
        "programs":{"room":{"source":"first.json","slot":1},"spring":{"source":"second.json","slot":12}},
        "presets":{
            "clean":{"source":"qc.json","setlist":"Live","position":8,"on_load":{"h90":"room"},
                "scenes":{"F":{"h90":"spring","selection":"manual"}}},
            "lead":{"source":"sounds/lead.json","setlist":"Studio","position":9,"on_load":{"h90":"room"}}
        },
        "collections":{"show":["lead","room"]}
    })
}

pub(super) fn files() -> Result<BTreeMap<String, Vec<u8>>> {
    let mut files = crate::source::example()?.files;
    let mut q = qc::source::example_preset()?;
    q.name = "Lead".into();
    q.midi.on_load.clear();
    files.insert("sounds/lead.json".into(), Source::from_qc(q)?.json()?);
    let portable = h90::tone::resolve_program(h90::tone::EXAMPLE.as_bytes(), None, false)?;
    files.insert(
        "second.json".into(),
        serde_json::to_vec(&portable["definition"])?,
    );
    Ok(files)
}

fn run(layout: &Value, scope: Scope, inv: &Inventory<'_>) -> Result<Value> {
    static FILES: std::sync::LazyLock<BTreeMap<String, Vec<u8>>> =
        std::sync::LazyLock::new(|| files().unwrap());
    let mut source = FILES.clone();
    plan(
        &serde_json::to_vec(layout)?,
        scope,
        inv,
        &recovery::Review::default(),
        |name| {
            source
                .remove(name)
                .context("missing or repeated member read")
        },
    )
}

fn action<'a>(plan: &'a Value, key: &str) -> &'a Value {
    plan["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == format!("sound/{key}"))
        .unwrap()
}

#[test]
fn shared_programs_precede_all_users_and_remaps_change_every_grid() -> Result<()> {
    let mut config = layout();
    let empty = Inventory::simulated_empty();
    let first = run(&config, Scope::Rig, &empty)?;
    assert_eq!(first, run(&config, Scope::Rig, &empty)?);
    assert_eq!(first["summary"]["proposed_creates"], 4);
    assert_eq!(
        first["placement_projection"]["repeat_configuration_changes"],
        0
    );
    assert_eq!(first["device_writes"], 0);
    assert_eq!(first["execution_allowed"], false);
    let blockers = first["blockers"].to_string();
    assert!(!blockers.contains("needs_declared_h90_load_role"));
    assert!(blockers.contains("stomp_creation_unsupported"));
    let mut seen = BTreeSet::new();
    for step in first["steps"].as_array().unwrap() {
        for id in step["depends_on"].as_array().unwrap() {
            assert!(seen.contains(id.as_str().unwrap()));
        }
        assert!(seen.insert(step["id"].as_str().unwrap()));
    }
    assert_eq!(
        action(&first, "room")["detail"]["used_by"],
        json!(["clean", "lead"])
    );
    assert_eq!(
        action(&first, "clean")["detail"]["links"][1]["sends_midi"],
        false
    );
    assert_eq!(action(&first, "clean")["detail"]["links"][1]["scene"], "F");
    config["programs"]["room"]["slot"] = json!(20);
    let next = run(&config, Scope::Rig, &empty)?;
    assert_ne!(first["review_sha256"], next["review_sha256"]);
    for key in ["clean", "lead"] {
        let old = &action(&first, key)["detail"];
        let new = &action(&next, key)["detail"];
        assert_eq!(old["links"][0]["program_change"], 0);
        assert_eq!(new["links"][0]["program_change"], 19);
        assert_ne!(
            old["desired_settings_sha256"],
            new["desired_settings_sha256"]
        );
        assert_eq!(old["source_revision"], new["source_revision"]);
    }
    assert_eq!(
        action(&first, "room")["detail"]["desired_settings_sha256"],
        action(&next, "room")["detail"]["desired_settings_sha256"]
    );
    Ok(())
}

#[test]
fn inventory_rebuilds_isolated_members_and_keeps_placement_and_hardware_separate() -> Result<()> {
    use crate::inventory::{Builder, Query};
    let inventory = |config: &Value| -> Result<crate::inventory::Inventory> {
        let mut source = files()?;
        let mut b = Builder::new(None)?;
        b.add_deployment(
            &serde_json::to_vec(config)?,
            &recovery::Review::default(),
            |name| source.remove(name).context("missing or repeated member"),
        )?;
        b.finish()
    };
    let mut config = layout();
    config["devices"]["qc"]["requirements"] = json!({"other":{"note":"Private note"}});
    let report = inventory(&config)?;
    let header = report.summary();
    assert_eq!(header["deployment"]["simulated_deployment_ready"], true);
    assert_eq!(header["totals"]["managed_sound"]["reopen"]["supported"], 4);
    assert_eq!(
        header["totals"]["managed_sound"]["replacement"]["unverified"],
        4
    );
    assert_eq!(header["totals"]["managed_sound"]["live"]["unverified"], 4);
    let query = |stage, state| Query {
        kind: Some("managed_sound"),
        stage: Some(stage),
        state: Some(state),
        ..Default::default()
    };
    assert_eq!(report.query(query("deploy", "supported"))?["matches"], 4);
    let shown = report.query(query("portable", "partial"))?;
    assert_eq!(shown["matches"], 1);
    assert_eq!(shown["rows"][0]["control"], "clean");
    assert!(!serde_json::to_string(&report)?.contains("Private note"));
    config["protected"] = json!([{"device":"h90","slot":12}]);
    let blocked = inventory(&config)?;
    assert_eq!(blocked.query(query("deploy", "blocked"))?["matches"], 4);
    assert_eq!(
        blocked.query(query("reconstruct", "supported"))?["matches"],
        4
    );
    assert_eq!(
        blocked.query(query("replacement", "supported"))?["matches"],
        0
    );
    Ok(())
}

#[test]
fn unresolved_sources_are_inventoried_without_claiming_a_rebuild() -> Result<()> {
    let mut b = crate::inventory::Builder::new(None)?;
    let source = json!({"format":"rigzen.deployment","version":1,"devices":{"qc":{"family":"quad-cortex"}},
        "presets":{"draft":{"source":"draft.yaml","setlist":"Demo","position":8}}});
    b.add_deployment(&serde_json::to_vec(&source)?, &Default::default(), |_| {
        Ok(crate::tone::example()?.into_bytes())
    })?;
    let result = b.finish()?;
    let row = &result.query(Default::default())?["rows"][0];
    assert_eq!(row["stages"]["portable"], "blocked");
    assert_eq!(row["stages"]["reconstruct"], "blocked");
    assert_eq!(row["stages"]["reopen"], "unverified");
    assert_eq!(row["stages"]["deploy"], "blocked");
    Ok(())
}

#[test]
fn scopes_include_prerequisites_without_unrequested_device_creations() -> Result<()> {
    let empty = Inventory::simulated_empty();
    let config = layout();
    for (scope, count) in [
        (Scope::Sound("lead".into()), 2),
        (Scope::Setlist("Live".into()), 3),
        (Scope::Collection("show".into()), 2),
        (Scope::Device(Device::H90), 2),
    ] {
        assert_eq!(run(&config, scope, &empty)?["summary"]["selected"], count);
    }
    let qc = run(&config, Scope::Device(Device::Qc), &empty)?;
    assert_eq!(action(&qc, "room")["action"], "blocked");
    assert_eq!(action(&qc, "room")["detail"]["verify_only"], true);
    assert!(qc["placement_projection"].is_null());
    let standalone = json!({"format":"rigzen.deployment","version":1,"devices":{"qc":{"family":"quad-cortex"}},
        "presets":{"lead":{"source":"sounds/lead.json","setlist":"Main","position":255}}});
    let solo = run(&standalone, Scope::Rig, &empty)?;
    assert_eq!(solo["summary"]["selected"], 1);
    assert!(
        solo["dependencies"]["manifest"]["devices"]
            .get("h90")
            .is_none()
    );
    assert!(
        solo["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b.as_str().unwrap().contains("catalog"))
    );
    assert!(run(&config, Scope::Sound("absent".into()), &empty).is_err());
    Ok(())
}

fn simulated(records: Value, managed: Value) -> Result<Inventory<'static>> {
    Inventory::simulation(&serde_json::to_vec(
        &json!({"format":"rigzen.deployment-simulation","version":1,"records":records,"managed":managed}),
    )?)
}

#[test]
fn matching_replay_skips_all_and_unrelated_records_are_untouched() -> Result<()> {
    let config = layout();
    let first = run(&config, Scope::Rig, &Inventory::simulated_empty())?;
    let mut records =
        vec![json!({"destination":{"device":"h90","slot":88},"observation":{"state":"protected"}})];
    for key in ["room", "spring", "clean", "lead"] {
        let item = &action(&first, key)["detail"];
        records.push(
            json!({"destination":item["destination"],"observation":{"state":"occupied",
            "identity":format!("unit-{key}"),"settings_sha256":item["desired_settings_sha256"]}}),
        );
    }
    let next = run(&config, Scope::Rig, &simulated(json!(records), json!({}))?)?;
    assert_eq!(next["summary"]["matching"], 4);
    assert_eq!(
        next["configuration_coverage"]["sound_outcomes"]["projected_match"],
        4
    );
    assert_eq!(next["summary"]["proposed_creates"], 0);
    assert!(
        !next["blockers"]
            .to_string()
            .contains("stomp_creation_unsupported")
    );
    assert_eq!(next["placement_projection"]["unrelated_records_checked"], 1);
    assert_eq!(
        next["placement_projection"]["unrelated_records_preserved"],
        true
    );
    assert_eq!(action(&next, "clean")["action"], "skip");
    assert_eq!(next["recall_verified"], false);
    Ok(())
}

#[test]
fn uncertainty_ownership_and_protection_never_authorize_replacement() -> Result<()> {
    let config = layout();
    let scenario = |state: Value, owner: Value| -> Result<Value> {
        let records = json!([{"destination":{"device":"h90","slot":12},"observation":state}]);
        run(
            &config,
            Scope::Sound("spring".into()),
            &simulated(records, owner)?,
        )
    };
    let changed =
        json!({"state":"occupied","identity":"saved","settings_sha256":digest(b"different")});
    let drift = scenario(changed.clone(), json!({"spring":"saved"}))?;
    assert_eq!(
        action(&drift, "spring")["detail"]["state"],
        "modified_managed"
    );
    assert_eq!(action(&drift, "spring")["action"], "update");
    assert_eq!(
        action(&drift, "spring")["detail"]["replacement_allowed"],
        false
    );
    assert!(drift["placement_projection"].is_null());
    let unrelated = scenario(changed.clone(), json!({}))?;
    assert_eq!(action(&unrelated, "spring")["detail"]["state"], "unrelated");
    for state in ["corrupt", "ambiguous", "unreadable", "protected"] {
        let plan = scenario(json!({"state":state}), json!({}))?;
        assert_eq!(action(&plan, "spring")["action"], "blocked");
        assert_eq!(action(&plan, "spring")["detail"]["state"], state);
        assert_eq!(plan["summary"]["proposed_creates"], 0);
    }
    let records = json!([{"destination":{"device":"h90","slot":12},"observation":changed},
        {"destination":{"device":"h90","slot":67},"observation":changed}]);
    let aliases = run(
        &config,
        Scope::Sound("spring".into()),
        &simulated(records, json!({}))?,
    )?;
    assert_eq!(action(&aliases, "spring")["detail"]["state"], "ambiguous");
    let mut protected = config.clone();
    protected["protected"] = json!([{"device":"h90","slot":12}]);
    let only = run(
        &protected,
        Scope::Sound("spring".into()),
        &Inventory::simulated_empty(),
    )?;
    assert_eq!(action(&only, "spring")["detail"]["state"], "protected");
    let absent = run(
        &config,
        Scope::Sound("spring".into()),
        &Inventory::archives(&[], None, None)?,
    )?;
    assert_eq!(action(&absent, "spring")["detail"]["state"], "unknown");
    Ok(())
}

#[test]
fn invalid_mappings_are_rejected_before_loading_any_private_files() -> Result<()> {
    for (path, value) in [
        ("/programs/room/slot", json!(12)),
        ("/programs/room/slot", json!(0)),
        ("/programs/room/source", json!("../file.yaml")),
        ("/programs/room/source", json!("C:/file.yaml")),
        ("/presets/lead/on_load/h90", json!("missing")),
        ("/devices/h90/channel", json!(17)),
        ("/presets/clean/scenes/F/selection", json!("auto")),
        ("/collections/show", json!(["lead", "lead"])),
    ] {
        let mut v = layout();
        *v.pointer_mut(path).unwrap() = value;
        assert!(
            plan(
                &serde_json::to_vec(&v)?,
                Scope::Rig,
                &Inventory::simulated_empty(),
                &recovery::Review::default(),
                |_| panic!("read before validation")
            )
            .is_err()
        );
    }
    let mut v = layout();
    v["devices"]["h90"]["first_pc"] = json!(127);
    v["programs"]["room"]["slot"] = json!(2);
    assert!(Layout::parse(&serde_json::to_vec(&v)?).is_err());
    v = layout();
    v["presets"]["lead"]["setlist"] = json!("Live");
    v["presets"]["lead"]["position"] = json!(8);
    assert!(Layout::parse(&serde_json::to_vec(&v)?).is_err());
    let mut json = serde_json::to_string(&layout())?;
    json.insert_str(1, "\"version\":1,");
    assert!(Layout::parse(json.as_bytes()).is_err());
    Ok(())
}

#[test]
fn h90_target_uses_checked_saved_entries_and_verified_init_only() -> Result<()> {
    let playlist = h90::install::guarded_target()?;
    let inventory = Inventory::archives(&[], Some(&playlist), None)?;
    let mut config = layout();
    config["programs"]["spring"]["slot"] = json!(99);
    let plan = run(&config, Scope::Device(Device::H90), &inventory)?;
    assert_eq!(action(&plan, "room")["detail"]["state"], "vacant");
    assert_eq!(action(&plan, "spring")["detail"]["state"], "unrelated");
    assert_eq!(plan["inventory"]["freshness_proven"], false);
    Ok(())
}

#[test]
fn a_plan_keeps_unresolved_drafts_and_firmware_changes_blocked() -> Result<()> {
    let layout = json!({"format":"rigzen.deployment","version":1,
        "devices":{"qc":{"family":"quad-cortex"}},
        "presets":{"clean":{"source":"clean.yaml","setlist":"Live","position":12}}});
    let mut target = crate::device_profile::embedded("qc")?;
    target.firmware = "4.2.0".into();
    target.revision += 1;
    for section in target.sections.values_mut() {
        if let Some(tag) = section.get_mut("firmware") {
            *tag = json!("4.2.0");
        }
    }
    let proposal = recovery::Review {
        qc_target: Some(&target),
        ..Default::default()
    };
    let report = plan(
        &serde_json::to_vec(&layout)?,
        Scope::Rig,
        &Inventory::simulated_empty(),
        &proposal,
        |_| Ok(crate::tone::example()?.into_bytes()),
    )?;
    assert_eq!(action(&report, "clean")["detail"]["state"], "unresolved");
    let qc = &report["configuration_coverage"]["devices"]["qc"]["prerequisites"];
    assert_eq!(qc["same_profile"], false);
    assert_eq!(qc["target_firmware"], "4.2.0");
    assert_eq!(qc["installed_firmware_verified"], false);
    assert_eq!(
        report["configuration_coverage"]["members"]["clean"]["definition"]["resolved"],
        false
    );
    assert_eq!(report["summary"]["proposed_creates"], 0);
    assert!(report["placement_projection"].is_null());
    assert!(
        report["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b.as_str().unwrap().contains("firmware"))
    );
    Ok(())
}

#[test]
fn deployment_does_not_replace_unrelated_midi_or_assume_an_undeclared_link() -> Result<()> {
    let mut config = layout();
    config["presets"]["clean"]
        .as_object_mut()
        .unwrap()
        .remove("on_load");
    assert!(
        run(
            &config,
            Scope::Sound("clean".into()),
            &Inventory::simulated_empty()
        )
        .is_err()
    );
    let mut members = files()?;
    let mut q = qc::source::example_preset()?;
    q.midi.on_load.insert(1, q.midi.on_load[&0]);
    members.insert("qc.json".into(), Source::from_qc(q)?.json()?);
    let result = plan(
        &serde_json::to_vec(&layout())?,
        Scope::Sound("clean".into()),
        &Inventory::simulated_empty(),
        &recovery::Review::default(),
        |name| members.remove(name).context("missing member"),
    );
    assert!(
        result
            .err()
            .unwrap()
            .to_string()
            .contains("unrelated QC MIDI")
    );
    Ok(())
}
