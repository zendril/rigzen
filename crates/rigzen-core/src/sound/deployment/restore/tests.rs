use super::super::tests::{files, layout};
use super::*;

use memory::Memory;
impl Memory {
    fn start(&mut self, job: &Job) -> Result<Value> {
        self.replace(Area::Journal);
        job.run(self, Mode::Start, None)
    }
    fn interrupt(&mut self, job: &Job, key: &str, after: Boundary) -> Result<Value> {
        job.run(self, Mode::Start, Some(Stop { key, after }))
    }
}
fn prepare(config: &Value, scope: Scope) -> Result<Job> {
    let mut source = files()?;
    Job::prepare(
        &serde_json::to_vec(config)?,
        scope,
        &recovery::Review::default(),
        |n| source.remove(n).context("missing source"),
    )
}
fn job() -> Result<Job> {
    prepare(&layout(), Scope::Rig)
}
fn sound<'a>(report: &'a Value, key: &str) -> &'a Value {
    report["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["key"] == key)
        .unwrap()
}

#[test]
fn clean_receivers_replacements_and_partial_loss_need_only_the_missing_creations() -> Result<()> {
    let job = job()?;
    let mut storage = Memory::default();
    let first = storage.start(&job)?;
    assert_eq!(first["simulation_complete"], true);
    let coverage = &first["configuration_coverage"];
    assert_eq!(coverage["simulation_complete"], true);
    assert_eq!(coverage["full_device_restore_complete"], false);
    assert_eq!(coverage["sound_outcomes"]["simulated_complete"], 4);
    assert_eq!(
        coverage["members"]["room"]["physical_restore_verified"],
        false
    );
    assert_eq!(first["simulated_saves_this_run"], 4);
    assert_eq!(first["additional_persistent_writes"], 0);
    assert_eq!(first["device_writes"], 0);
    assert_eq!(first["saved_on_device"], false);
    assert_eq!(first["recall_verified"], false);
    assert!(!first["physical_blockers"].as_array().unwrap().is_empty());
    let before = storage.data.clone();
    for mode in [Mode::Inspect, Mode::Audit, Mode::Resume] {
        let report = job.run(&mut storage, mode, None)?;
        assert_eq!(&report["configuration_coverage"], coverage);
        assert_eq!(report["simulation_complete"], true);
        assert_eq!(report["simulated_saves_this_run"], 0);
        assert_eq!(report["remaining"], json!([]));
        assert_eq!(storage.data, before);
    }
    assert_eq!(storage.start(&job)?["simulated_saves_this_run"], 0);
    for (lost, survives) in [(Area::Qc, Area::H90), (Area::H90, Area::Qc)] {
        storage.replace(lost);
        let preserved = storage.data[&survives].clone();
        let report = storage.start(&job)?;
        assert_eq!(report["simulation_complete"], true);
        assert_eq!(report["simulated_saves_this_run"], 2);
        assert_eq!(storage.data[&survives], preserved);
    }
    storage.data.get_mut(&Area::H90).unwrap().remove("12.h90");
    let missing = storage.start(&job)?;
    assert_eq!(missing["simulated_saves_this_run"], 1);
    assert_eq!(missing["simulation_complete"], true);
    Ok(())
}

#[test]
fn every_save_boundary_reconciles_or_stops_without_a_second_publication() -> Result<()> {
    use Boundary::*;
    let job = job()?;
    for key in ["room", "spring", "clean"] {
        for phase in [
            Preflight,
            Intent,
            AfterSave,
            Delivery,
            Readback,
            Persistence,
            Complete,
        ] {
            let mut storage = Memory::default();
            let paused = storage.interrupt(&job, key, phase)?;
            let earlier = storage.writes;
            let audit = job.run(&mut storage, Mode::Audit, None)?;
            assert_eq!(audit["journal_head"], paused["journal_head"]);
            assert_eq!(storage.writes, earlier);
            let result = job.run(&mut storage, Mode::Resume, None)?;
            if phase == Intent {
                assert_eq!(sound(&result, key)["state"], "delivery_uncertain");
                assert_eq!(
                    result["configuration_coverage"]["members"][key]["evidence"],
                    "uncertain"
                );
                assert_eq!(result["configuration_coverage"]["issues"], result["issues"]);
                assert_eq!(result["recovery_required"], true);
                assert_eq!(result["remaining"], json!([]));
                assert_eq!(storage.writes, earlier);
            } else {
                if phase == AfterSave {
                    assert_eq!(
                        paused["configuration_coverage"]["members"][key]["evidence"],
                        "uncertain"
                    );
                    assert_eq!(
                        result["configuration_coverage"]["members"][key]["evidence"],
                        "simulated_complete"
                    );
                    assert_eq!(sound(&paused, key)["next"], "reconcile_and_verify");
                    assert_eq!(sound(&result, key)["reconciled"], true);
                }
                assert_eq!(result["simulation_complete"], true, "{phase:?} {key}");
                assert_eq!(storage.writes, 4);
                assert_eq!(
                    job.run(&mut storage, Mode::Audit, None)?["simulation_complete"],
                    true
                );
            }
        }
    }
    Ok(())
}

#[test]
fn moved_and_foreign_h90_records_cannot_stand_in_for_the_original() -> Result<()> {
    let job = prepare(&layout(), Scope::Sound("room".into()))?;
    let mut store = Memory::default();
    store.start(&job)?;
    let original = store.read(Area::H90, "01.h90")?;
    store
        .data
        .get_mut(&Area::H90)
        .unwrap()
        .insert("02.h90".into(), original);
    assert_eq!(store.start(&job)?["recovery_required"], true);
    store.data.get_mut(&Area::H90).unwrap().remove("02.h90");
    store.generations.insert(Area::H90, 5);
    let refused = store.start(&job)?;
    assert_eq!(refused["issues"]["sound/room"], "conflict");
    assert_eq!(store.writes, 1);
    Ok(())
}

#[test]
fn damaged_in_flight_data_must_not_be_skipped_or_recreated() -> Result<()> {
    let job = prepare(&layout(), Scope::Sound("spring".into()))?;
    for (phase, expected) in [
        (Boundary::AfterSave, "delivery_uncertain"),
        (Boundary::Delivery, "verification_failed"),
        (Boundary::Readback, "verification_failed"),
    ] {
        let mut storage = Memory::default();
        storage.interrupt(&job, "spring", phase)?;
        storage
            .data
            .get_mut(&Area::H90)
            .unwrap()
            .insert("12.h90".into(), vec![2, 1, 3]);
        let attempt = job.run(&mut storage, Mode::Resume, None)?;
        assert_eq!(sound(&attempt, "spring")["state"], expected);
        assert_eq!(attempt["remaining"], json!([]));
        assert_eq!(storage.writes, 1);
    }
    Ok(())
}

#[test]
fn failed_delivery_and_lost_acknowledgement_do_not_resend() -> Result<()> {
    let job = prepare(&layout(), Scope::Sound("spring".into()))?;
    for delivered in [false, true] {
        let mut storage = Memory {
            fail: Some((Area::H90, delivered)),
            ..Default::default()
        };
        assert!(storage.start(&job).is_err());
        storage.fail = None;
        let result = job.run(&mut storage, Mode::Resume, None)?;
        assert_eq!(result["simulation_complete"], delivered);
        assert_eq!(result["recovery_required"], !delivered);
        assert_eq!(result["simulated_saves_this_run"], 0);
        assert_eq!(storage.writes, usize::from(delivered));
    }
    Ok(())
}

#[test]
fn changed_input_binding_unrelated_records_and_active_edits_stop_remaining_work() -> Result<()> {
    let job = job()?;
    let mut storage = Memory::default();
    storage.interrupt(&job, "room", Boundary::Complete)?;
    let mut changed = layout();
    changed["presets"]["lead"]["position"] = json!(10);
    let other = prepare(&changed, Scope::Rig)?;
    assert!(other.run(&mut storage, Mode::Resume, None).is_err());
    let mut another = storage.clone();
    another.replace(Area::Qc);
    assert!(job.run(&mut another, Mode::Resume, None).is_err());
    for (area, record, issue) in [
        (Area::Qc, "working-edit", "working_edit"),
        (Area::H90, "99.h90", "preservation"),
        (Area::H90, "01.h90", "sound/room"),
    ] {
        let mut s = storage.clone();
        s.data
            .entry(area)
            .or_default()
            .insert(record.into(), b"changed".to_vec());
        let original = s.data.clone();
        let result = job.run(&mut s, Mode::Resume, None)?;
        assert!(result["issues"].get(issue).is_some());
        assert_eq!(s.data, original);
        assert_eq!(s.writes, 1);
    }
    storage.data.get_mut(&Area::H90).unwrap().remove("01.h90");
    let lost = job.run(&mut storage, Mode::Resume, None)?;
    assert_eq!(sound(&lost, "room")["state"], "conflict");
    assert_eq!(storage.writes, 1);
    Ok(())
}

#[test]
fn a_gap_or_bad_checkpoint_is_rejected_and_a_lost_cache_replays_the_tail() -> Result<()> {
    let job = prepare(&layout(), Scope::Sound("room".into()))?;
    let mut storage = Memory {
        interrupted_cache: true,
        ..Default::default()
    };
    assert!(storage.start(&job).is_err());
    storage.interrupted_cache = false;
    assert_eq!(
        job.run(&mut storage, Mode::Resume, None)?["simulation_complete"],
        true
    );
    assert_eq!(storage.writes, 1);
    let mut s = Memory::default();
    s.interrupt(&job, "room", Boundary::Readback)?;
    let partial = s.read(Area::Journal, "checkpoint.json")?;
    job.run(&mut s, Mode::Resume, None)?;
    s.data
        .get_mut(&Area::Journal)
        .unwrap()
        .insert("checkpoint.json".into(), partial);
    assert_eq!(
        job.run(&mut s, Mode::Audit, None)?["simulation_complete"],
        true
    );
    assert_eq!(
        job.run(&mut s, Mode::Resume, None)?["simulated_saves_this_run"],
        0
    );
    for name in ["checkpoint.json", "00000001.json", "run.json"] {
        let mut bad = s.clone();
        bad.data
            .get_mut(&Area::Journal)
            .unwrap()
            .get_mut(name)
            .unwrap()
            .push(32);
        assert!(job.run(&mut bad, Mode::Audit, None).is_err());
        assert_eq!(bad.writes, 1);
    }
    s.data
        .get_mut(&Area::Journal)
        .unwrap()
        .remove("00000001.json");
    assert!(job.run(&mut s, Mode::Resume, None).is_err());
    Ok(())
}

#[test]
fn protected_or_corrupted_positions_and_missing_pedal_dependencies_block_the_whole_run()
-> Result<()> {
    let mut config = layout();
    config["protected"] = json!([{"device":"h90","slot":12}]);
    let mut s = Memory::default();
    let review = s.start(&prepare(&config, Scope::Rig)?)?;
    assert_eq!(review["recovery_required"], true);
    assert_eq!(s.writes, 0);
    let qc = prepare(&layout(), Scope::Device(Device::Qc))?;
    assert_eq!(s.start(&qc)?["recovery_required"], true);
    assert_eq!(s.writes, 0);
    let h = prepare(&layout(), Scope::Device(Device::H90))?;
    assert_eq!(s.start(&h)?["simulated_saves_this_run"], 2);
    assert_eq!(s.start(&qc)?["simulated_saves_this_run"], 2);
    s.data
        .get_mut(&Area::H90)
        .unwrap()
        .insert("12.h90".into(), vec![1, 2, 3]);
    s.replace(Area::Qc);
    let conflict = s.start(&job()?)?;
    assert_eq!(conflict["issues"]["sound/spring"], "conflict");
    assert_eq!(
        conflict["configuration_coverage"]["members"]["spring"]["evidence"],
        "held"
    );
    assert_eq!(conflict["simulated_saves_this_run"], 0);
    Ok(())
}

fn exercise(config: &Value) -> Result<Value> {
    let mut source = files()?;
    acceptance(
        &serde_json::to_vec(config)?,
        &recovery::Review::default(),
        None,
        |name| source.remove(name).context("missing or repeated read"),
    )
}

#[test]
fn acceptance_replaces_each_receiver_and_reconciles_interrupted_work() -> Result<()> {
    let report = exercise(&layout())?;
    assert_eq!(report["status"], "simulation_passed");
    assert_eq!(report["preflight"]["relationships_verified"], true);
    assert_eq!(report["physical_restore_verified"], false);
    assert_eq!(report["full_device_restore_complete"], false);
    assert_eq!(report["device_writes"], 0);
    assert_eq!(report["listening_verified"], false);
    assert!(report["musical_checks"]["measurements"].is_null());
    assert_eq!(report["configuration_coverage"]["selected_sounds"], 4);
    let cases = &report["scenarios"];
    assert_eq!(cases["empty_rig"]["simulated_saves"], 4);
    assert_eq!(cases["empty_rig"]["repeat_configuration_writes"], 0);
    let stops = &cases["interruptions"];
    for device in ["qc", "h90"] {
        let replacement = &cases["replace"][device];
        assert_eq!(replacement["simulated_saves"], 2);
        assert_eq!(replacement["preserved_sounds"], 2);
        assert_eq!(replacement["repeat_configuration_writes"], 0);
        let save = &stops["publication"][device];
        assert_eq!(save["absent_after_intent"], "delivery_uncertain");
        assert_eq!(save["uncertain_retries"], 0);
        assert_eq!(save["lost_acknowledgement"], "reconciled");
        assert_eq!(save["simulated_saves"], 4);
        assert_eq!(save["repeat_configuration_writes"], 0);
    }
    for sound in ["clean", "lead"] {
        let q = &stops["qc_construction"][sound];
        for key in ["after_block_insertion", "after_parameter_value"] {
            let at = q[key].as_u64().unwrap();
            assert!(at > 0 && at < q["total"].as_u64().unwrap());
        }
    }
    for (name, step) in [("recall", "recall"), ("final_verification", "preservation")] {
        assert_eq!(stops[name]["step"], step);
        assert_eq!(stops[name]["reverified"], true);
        assert_eq!(stops[name]["resume_configuration_writes"], 0);
    }
    Ok(())
}

#[test]
fn acceptance_handles_one_device_and_holds_an_entire_protected_rig() -> Result<()> {
    let qc_only = json!({"format":"rigzen.deployment","version":1,"devices":{"qc":{"family":"quad-cortex"}},
        "presets":{"lead":{"source":"sounds/lead.json","setlist":"Main","position":255}}});
    let check = exercise(&qc_only)?;
    let single = &check["scenarios"]["replace"];
    assert_eq!(single["qc"]["preserved_sounds"], 0);
    assert_eq!(single["qc"]["simulated_saves"], 1);
    assert!(single.get("h90").is_none());
    let mut config = layout();
    config["protected"] = json!([{"device":"h90","slot":12}]);
    let blocked = exercise(&config)?;
    assert_eq!(blocked["status"], "blocked");
    assert_eq!(blocked["simulation_complete"], false);
    assert_eq!(blocked["preflight"]["placement_ok"], false);
    assert_eq!(blocked["preflight"]["relationships_verified"], true);
    assert!(blocked["scenarios"].is_null());
    assert_eq!(
        blocked["configuration_coverage"]["members"]["spring"]["position_review"]["state"],
        "protected"
    );
    config["programs"]["spring"]["source"] = json!("absent.json");
    assert!(exercise(&config).is_err());
    Ok(())
}
