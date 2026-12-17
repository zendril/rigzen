//! Require the completed serial journal, original reference, fresh trial
//! confirmation and single-port readbacks on the synthetic transport.
use super::*;

pub(super) fn grid(n: usize) -> Result<Preset> {
    let mut p = serial_buffer(11)?;
    if n >= 1 {
        p.chains[1].out_portid = 19;
    }
    if n >= 2 {
        p.chains[3].out_portid = 19;
    }
    if n >= 3 {
        p.chains[2].in_portid = 1;
    }
    Ok(p)
}

fn plan(reference: Preset) -> Result<WorkingPlan> {
    let prior = |t| make_capture(t, listing(), 0, "Prior", reference.encode_to_vec());
    let mut target = grid(0)?;
    target.name = "Serial".into();
    let s = Source::draft(Some(&target.encode_to_vec()), None, None, None, None)?;
    let route = Installer::source(&s, &Default::default(), None)?
        .qc_plan(prior(1)?, prior(2)?, 7, None)?
        .working(sample(3, 0)?)?;
    let record = route.record()?;
    let models = route.replay(&record, |n| {
        observation(4 + n as u64, n > 0, serial_buffer(n)?, 0)
    })?;
    assert_eq!(models.review()["phase"], "models");
    let record = models.record()?;
    let inspect = models.replay(&record, |n| {
        observation(7 + n as u64, true, serial_buffer(n + 2)?, 0)
    })?;
    assert_eq!(inspect.review()["phase"], "inspect");
    Ok(inspect)
}
fn reference() -> Result<Preset> {
    let mut p = grid(3)?;
    p.name = "Prior".into();
    Ok(p)
}
fn study() -> Result<qc::wire::PortPlan> {
    plan(reference()?)?.port_study(observation(17, true, grid(0)?, 0)?)
}

#[test]
fn reference_ports_reject_input_drift_and_unknown_routes() -> Result<()> {
    let valid = || observation(17, true, grid(0)?, 0);
    assert!(super::plan()?.port_study(valid()?).is_err());
    for fault in 0..6 {
        let mut p = reference()?;
        match fault {
            0 => p.chains[2].in_portid = 12,
            1 => p.chains[1].in_portid = 1,
            2 => p.scene_labels[0] = "New".into(),
            3 => p.midi_messages[0] = pc(0),
            4 => {
                p.chains[2].models[0].params[0].param_values = vec![ParamValue::from_float(0.5); 8]
            }
            _ => p.chains[1].out_portid = 16,
        }
        assert!(plan(p)?.port_study(valid()?).is_err());
    }
    assert!(
        plan(reference()?)?
            .port_study(observation(16, true, grid(0)?, 0)?)
            .is_err()
    );
    assert!(
        plan(reference()?)?
            .port_study(observation(17, true, grid(1)?, 0)?)
            .is_err()
    );
    assert!(study()?.authorize("another study").is_err());
    Ok(())
}

#[test]
fn reference_ports_check_every_update_and_independent_export() -> Result<()> {
    let plan = study()?;
    let id = plan.review()["build_id"].as_str().unwrap().to_owned();
    let record = serde_json::to_vec_pretty(plan.review())?;
    let mut mock = Device {
        ports: true,
        ..Default::default()
    };
    let result = build_working(&mut mock, study()?.authorize(&id)?, |_| Ok(()))?;
    assert_eq!(mock.writes, 3);
    assert_eq!(result["midi_written"], false);
    assert_eq!(result["saved"], false);
    let read = |n| observation(18 + n as u64, true, grid(n)?, 0);
    let changed = |n| {
        let mut p = grid(n)?;
        if n == 2 {
            p.scene_labels[2] = "Other".into();
        }
        observation(18 + n as u64, true, p, 0)
    };
    let last = || observation(22, true, grid(3)?, 0);
    assert!(study()?.verify(&id, &record, changed, last()?).is_err());
    assert!(
        study()?
            .verify(&id, &record, read, observation(22, true, grid(2)?, 0)?)
            .is_err()
    );
    let result = plan.verify(&id, &record, read, last()?)?;
    assert_eq!(result.report["reference_ports_match"], true);
    assert_eq!(result.report["route_status"], "unresolved");
    assert_eq!(result.report["reference_reconstruction_verified"], false);
    let mut expected = grid(3)?;
    expected.name = "Serial".into();
    assert_eq!(
        Source::from_yaml(result.observed_yaml.as_bytes())?
            .build()?
            .files["qc-offline.pb"],
        expected.encode_to_vec()
    );
    for fault in [
        Fault::UnknownDelivery,
        Fault::Collateral,
        Fault::WrongPointer,
        Fault::Before,
    ] {
        let mut mock = Device {
            ports: true,
            fault,
            ..Default::default()
        };
        assert!(build_working(&mut mock, study()?.authorize(&id)?, |_| Ok(())).is_err());
        assert_eq!(mock.writes, usize::from(fault != Fault::Before));
    }
    Ok(())
}

// This second flow receives only a single final YAML and an unrelated
// starting observation. No reference preset or previous sound exists.
fn installed(count: usize) -> Result<Preset> {
    let mut p = if count < 12 {
        serial_buffer(count)?
    } else {
        grid(count - 12)?
    };
    p.recompile_code_1 = vec![0];
    p.recompile_code_2 = vec![0];
    if count >= 12 {
        p.scene_labels[0] = "Start".into();
    }
    Ok(p)
}
fn observed(count: usize, time: u64) -> Result<VacantGrid> {
    observation(time, count > 0, installed(count)?, 0)
}
fn standalone(mut p: Preset) -> Result<crate::source::QcPlan> {
    p.name = "Portable".into();
    let yaml = Source::draft(Some(&p.encode_to_vec()), None, None, None, None)?.yaml()?;
    let source = Source::from_yaml(yaml.as_bytes())?;
    Installer::source(&source, &Default::default(), None)?.qc_plan(
        capture(1)?,
        capture(2)?,
        7,
        None,
    )
}
fn reached_ports() -> Result<WorkingPlan> {
    let mut build = standalone(installed(15)?)?.stored_ports(observed(0, 3)?)?;
    let mut start = 0usize;
    let mut time = 4u64;
    for (phase, count) in [("routing", 2), ("models", 9), ("settings", 1)] {
        assert_eq!(build.review()["phase"], phase);
        assert_eq!(build.review()["request_count"], count);
        assert_eq!(
            build.review()["stored_port_trial"]["requires_original_sound"],
            false
        );
        let record = build.record()?;
        build = build.replay(&record, |n| observed(start + n, time + n as u64))?;
        start += count;
        time += count as u64 + 1;
    }
    assert_eq!(build.review()["phase"], "stored_ports");
    assert_eq!(build.review()["request_count"], 3);
    assert_eq!(
        build.review()["stored_port_trial"]["signal_flow_inferred"],
        false
    );
    Ok(build)
}

#[test]
fn standalone_stored_ports_rebuild_uses_no_reference_and_cannot_save() -> Result<()> {
    let finish = || -> Result<WorkingPlan> {
        let step = reached_ports()?;
        let record = step.record()?;
        step.replay(&record, |n| observed(n + 12, 21 + n as u64))
    };
    let source = standalone(installed(15)?)?;
    let select = capture(1)?.plan_selection(capture(2)?, 7, None)?;
    let preview = source.trial_sequence(&select, None, true)?;
    assert_eq!(
        preview["placement"]["stored_port_trial"]["save_supported"],
        false
    );
    assert!(source.trial_sequence(&select, None, false).is_err());
    let plan = finish()?;
    let check = plan.check_trial(&observed(15, 27)?, &observed(15, 29)?)?;
    assert_eq!(check["stored_ports_checked"], true);
    assert!(
        plan.check_trial(&observed(12, 27)?, &observed(15, 29)?)
            .is_err()
    );
    assert_eq!(plan.review()["phase"], "inspect");
    assert_eq!(plan.review()["settings_match_except_name_and_midi"], true);
    assert_eq!(plan.review()["midi_matches"], true);
    assert!(plan.save(None).is_err());
    assert!(finish()?.on_load(1).is_err());
    assert!(finish()?.port_study(observed(15, 30)?).is_err());
    Ok(())
}

#[test]
fn standalone_stored_ports_never_relaxes_ordinary_routes_or_other_settings() -> Result<()> {
    assert!(
        standalone(installed(15)?)?
            .working(observed(0, 3)?)
            .is_err()
    );
    for fault in 0..5 {
        let mut p = installed(15)?;
        match fault {
            0 => p.midi_messages[0] = pc(0),
            1 => p.chains[1].out_portid = 0,
            2 => p.recompile_code_1 = vec![1],
            3 => p.chains[2].in_portid = 2,
            _ => p.chains[2].split_control_points = vec![Split { split: 1, mix: 4 }],
        }
        assert!(standalone(p)?.stored_ports(observed(0, 3)?).is_err());
    }
    let stage = reached_ports()?;
    let record = stage.record()?;
    let changed = |n: usize| {
        let mut p = installed(12 + n)?;
        if n == 3 {
            p.layout_code_1[0] += 1;
        }
        observation(21 + n as u64, true, p, 0)
    };
    assert!(stage.replay(&record, changed).is_err());
    Ok(())
}
