use super::*;
use crate::{
    capture::{VacantSelectionPermit, VacantSelectionPlan},
    qc::wire::{VacantSelectionStep, select_from_vacant},
};

fn plan(to: u8) -> Result<VacantSelectionPlan> {
    sample(1, 0)?.plan_selection(sample(2, 0)?, to, (to == 0).then_some("Prior"))
}

fn id(plan: &VacantSelectionPlan) -> Result<String> {
    Ok(serde_json::to_value(plan)?["selection_id"]
        .as_str()
        .unwrap()
        .to_owned())
}

fn permit(to: u8) -> Result<VacantSelectionPermit> {
    plan(to)?.authorize(&id(&plan(to)?)?)
}

fn at(t: u64, position: u8, catalog: Vec<u8>, directory: Vec<u8>) -> Result<VacantGrid> {
    VacantGrid::new(
        Observation {
            device: device(),
            observed_us: t,
            position,
            active_scene: 0,
            dirty: false,
        },
        buffer(0)?.encode_to_vec(),
        directory,
        catalog,
    )
}

#[test]
fn vacant_selection_requires_ordered_clean_matching_sources_and_a_distinct_reviewed_target()
-> Result<()> {
    let original = sample(1, 0)?;
    let mut midi = buffer(0)?;
    midi.midi_messages[0] = pc(2);
    let mut titled = buffer(0)?;
    titled.name = "Unexpected".into();
    for check in [
        sample(1, 0)?,
        observation(2, true, buffer(0)?, 0)?,
        observation(2, false, buffer(0)?, 1)?,
        observation(2, false, buffer(1)?, 0)?,
        observation(2, false, buffer(2)?, 0)?,
        observation(2, false, titled, 0)?,
        observation(2, false, midi, 0)?,
        at(2, 8, working_catalog(), listing())?,
        at(2, 7, vec![1], listing())?,
        VacantGrid::example(
            2,
            7,
            false,
            listing(),
            &working_catalog(),
            buffer(0)?.encode_to_vec(),
        )?,
    ] {
        assert!(original.plan_selection(check, 8, None).is_err());
    }
    for (to, name) in [(7, None), (0, None), (8, Some("Prior")), (0, Some("prior"))] {
        assert!(original.plan_selection(sample(2, 0)?, to, name).is_err());
    }
    for (phase, dirty, scene) in [(0, true, 0), (2, false, 0), (0, false, 1)] {
        let same = |t| observation(t, dirty, buffer(phase)?, scene);
        assert!(same(1)?.plan_selection(same(2)?, 8, None).is_err());
    }
    let mut directory = listing();
    directory.truncate(directory.len() - 2);
    directory.extend(bytes(58, &[40, 1]));
    let with_unknown = |t| at(t, 7, working_catalog(), directory.clone());
    assert!(original.plan_selection(with_unknown(2)?, 8, None).is_err());
    assert!(
        with_unknown(1)?
            .plan_selection(with_unknown(2)?, 255, None)
            .is_err()
    );
    let review = id(&plan(8)?)?;
    assert!(plan(9)?.authorize(&review).is_err());
    assert!(plan(0)?.authorize(&review).is_err());
    assert!(
        original
            .plan_selection(sample(3, 0)?, 8, None)?
            .authorize(&review)
            .is_err()
    );
    Ok(())
}

#[test]
fn vacant_selection_replay_requires_fresh_source_and_exact_clean_target() -> Result<()> {
    let named = permit(0)?;
    let vacant = permit(8)?;
    let before = sample(3, 0)?;
    let after = at(4, 8, working_catalog(), listing())?;
    assert_eq!(
        named.verify_named(&before, &capture(4)?)?["observed"]["name"],
        "Prior"
    );
    assert_eq!(
        vacant.verify_vacant(&before, &after)?["observed"]["structural_checks_passed"],
        true
    );
    assert!(named.verify_vacant(&before, &after).is_err());
    assert!(vacant.verify_named(&before, &capture(4)?).is_err());
    assert!(named.verify_named(&sample(2, 0)?, &capture(4)?).is_err());
    assert!(named.verify_named(&before, &capture(3)?).is_err());
    for invalid in [
        at(3, 8, working_catalog(), listing())?,
        at(4, 9, working_catalog(), listing())?,
        at(4, 8, working_catalog(), saved_listing(Fault::None))?,
        at(4, 8, vec![1], listing())?,
    ] {
        assert!(vacant.verify_vacant(&before, &invalid).is_err());
    }
    Ok(())
}

#[test]
fn vacant_selection_backs_up_and_rechecks_before_one_switch_without_retry_or_save() -> Result<()> {
    use Fault::*;
    for to in [0, 8] {
        for fault in [
            None,
            Before,
            Backup,
            Intent,
            ChangedDuringBackup,
            UnknownDelivery,
            WrongPointer,
            Collateral,
            Directory,
            ReadbackLog,
            Occupied,
        ] {
            if to == 0 && fault == Occupied {
                continue;
            }
            let mut device = Device {
                select: Some(to),
                fault,
                ..Default::default()
            };
            let mut log = vec![];
            let result = select_from_vacant(&mut device, permit(to)?, |event| {
                let (step, failure) = match event {
                    VacantSelectionStep::Before(s) => {
                        assert_eq!(s.position(), 7);
                        ("backup", Backup)
                    }
                    VacantSelectionStep::Intent => ("intent", Intent),
                    VacantSelectionStep::Named(s) => {
                        assert_eq!(s.position, 0);
                        ("named", ReadbackLog)
                    }
                    VacantSelectionStep::Vacant(s) => {
                        assert_eq!(s.position(), 8);
                        ("vacant", ReadbackLog)
                    }
                };
                log.push(step);
                ensure!(fault != failure, "journal failed");
                Ok(())
            });
            assert_eq!(result.is_ok(), fault == None, "{to} {fault:?} {result:?}");
            let blocked = matches!(fault, Before | Backup | Intent | ChangedDuringBackup);
            assert_eq!(device.writes, usize::from(!blocked), "{to} {fault:?}");
            if !blocked {
                assert!(log.starts_with(&["backup", "intent"]));
            }
            if let Ok(result) = result {
                assert_eq!(
                    log,
                    ["backup", "intent", if to == 0 { "named" } else { "vacant" }]
                );
                assert_eq!(result["position"], to);
                assert_eq!(result["save_sent"], false);
                assert_eq!(result["grid_edit_sent"], false);
                assert_eq!(result["automatic_return"], false);
                assert_eq!(result["saved_bytes_verified"], false);
            }
        }
    }
    Ok(())
}
