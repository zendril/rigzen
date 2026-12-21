//! Every edit is separately proven on both branches of a disconnected
//! pair. A serial receipt, changed scope or partial run confers no proof.
use super::*;

pub(super) fn preview_pair(kind: StructuralTest) -> Result<VerificationPlan> {
    VerificationPlan::parallel_structure(source()?, 8, kind, Isolation::default())
}

fn board(kind: StructuralTest) -> Result<Board> {
    Ok(Board {
        parallel: true,
        ..Board::new(kind)?
    })
}

#[test]
fn split_evidence_requires_both_exact_round_trips_and_clean_final_selection() -> Result<()> {
    for kind in [Move, Remove, Replace] {
        let plan = preview_pair(kind)?;
        let review = plan.review();
        let edits = if kind == Replace { 14 } else { 9 };
        assert_eq!(review["grid_requests"], edits);
        assert_eq!(review["version"], 2);
        assert_eq!(review["port_writes"], 0);
        assert_eq!(review["selection_requests"], 2);
        assert_eq!(review["disconnected_rows"], json!([3, 4]));
        assert!(
            preview(kind)?
                .approve(review["plan_id"].as_str().unwrap())
                .is_err()
        );
        let mut device = board(kind)?;
        let mut proof = Archive::default();
        let result = proof.run(&mut device)?;
        assert_eq!(result["version"], 2);
        assert_eq!(result["clean_blank"], true);
        assert_eq!((device.receiver.edits, device.receiver.recalls), (edits, 2));
        assert_eq!(
            device.receiver.grid.encode_to_vec(),
            source()?.working_grid()
        );

        let empty = || qc::Catalog::from_target(&structure_catalog());
        let branch_only = proof.replay(empty()?, review)?;
        assert!(!branch_only.structure_verified(kind));
        assert!(
            branch_only
                .verified_parallel_structural_operations()
                .is_empty()
        );
        let mut serial = Archive::default();
        serial.run(&mut Board::new(kind)?)?;
        assert!(serial.replay(empty()?, review).is_err());
        assert!(proof.replay(empty()?, preview(kind)?.review()).is_err());
        let verified = serial.replay(branch_only, preview(kind)?.review())?;
        assert_eq!(
            verified.verified_parallel_structural_operations(),
            [kind].into()
        );
        assert!(verified.check_trial_device(&digest(b"other")).is_err());
        let mut short = proof.clone();
        short.events.pop();
        assert!(short.replay(empty()?, review).is_err());
        let mut tampered = proof;
        let event = tampered
            .events
            .iter_mut()
            .find(|e| e["task"]["row"] == 3)
            .unwrap();
        event["task"]["row"] = 2.into();
        assert!(tampered.replay(empty()?, review).is_err());
    }
    Ok(())
}

#[test]
fn split_trial_stops_before_more_writes_on_any_affected_or_unrelated_change() -> Result<()> {
    for (kind, n, fault) in [
        (Move, 1, Fault::Route),
        (Move, 8, Fault::OldBypass),
        (Remove, 8, Fault::Uncertain),
        (Replace, 10, Fault::WrongDefault),
        (Replace, 14, Fault::BrokenReturn),
    ] {
        let mut device = board(kind)?;
        device.fault = Some((n, fault));
        let mut proof = Archive::default();
        assert!(proof.run(&mut device).is_err());
        assert_eq!(device.receiver.edits, n);
        assert_eq!(device.receiver.recalls, usize::from(kind == Replace));
        assert!(
            proof
                .replay(
                    qc::Catalog::from_target(&structure_catalog())?,
                    preview_pair(kind)?.review()
                )
                .is_err()
        );
    }
    Ok(())
}
