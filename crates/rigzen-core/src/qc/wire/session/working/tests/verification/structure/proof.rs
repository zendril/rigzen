use super::*;
use qc::wire::catalog_structure::{Change, compare, request};

#[test]
fn removal_from_a_full_connected_row_requires_an_exact_untouched_vacancy() -> Result<()> {
    let mut p = buffer(1)?;
    for (i, block) in p.chains[0].models.iter_mut().enumerate() {
        block.hash = 10;
        block.params.push(qc::preset::Param {
            param_values: vec![ParamValue::from_float(0.5); 8],
            ..Default::default()
        });
        p.bypass[0].columns[i].scene_mode = Some(false);
    }
    let before = p.encode_to_vec();
    let remove = Change::Remove { column: 0, id: 10 };
    assert_eq!(request(32, 0, remove, &before)?.0, GRID);
    let mut blank = buffer(1)?;
    p.chains[0].models[0] = blank.chains[0].models.remove(0);
    p.bypass[0].columns[0] = blank.bypass[0].columns.remove(0);
    compare(0, remove, &before, &p.encode_to_vec(), None)?;
    p.chains[0].models[0].notify_flag = Some(true);
    assert!(compare(0, remove, &before, &p.encode_to_vec(), None).is_err());
    let mut occupied = Preset::decode(before.as_slice())?;
    occupied.chains[2].models[0].hash = 4003;
    assert!(request(33, 0, remove, &occupied.encode_to_vec()).is_err());
    Ok(())
}

#[test]
fn structural_journal_requires_exact_scoped_events_and_final_confirmation() -> Result<()> {
    let mut report = Archive::default();
    report.run(&mut Board::new(Replace)?)?;
    let plan = preview(Replace)?;
    let review = plan.review();
    let replay = |archive: &Archive, summary: &Value| {
        archive.replay(qc::Catalog::from_target(&structure_catalog())?, summary)
    };
    let mut wrong = review.clone();
    wrong["grid_requests"] = 8.into();
    assert!(replay(&report, &wrong).is_err());
    for i in 0..report.events.len() {
        let mut short = report.clone();
        short.events.truncate(i);
        assert!(replay(&short, review).is_err());
        let mut extra = report.clone();
        extra.events[i]["unchecked"] = true.into();
        assert!(replay(&extra, review).is_err());
    }
    let mut extra = report.clone();
    extra.events.push(json!({"sequence":extra.events.len()+1}));
    assert!(replay(&extra, review).is_err());
    for (&n, raw) in &report.grids {
        let mut missing = report.clone();
        missing.grids.remove(&n);
        assert!(replay(&missing, review).is_err());
        let mut bad = report.clone();
        let mut after = Preset::decode(raw.as_slice())?;
        after.chains[0].out_portid = 23;
        let bytes = after.encode_to_vec();
        bad.events[n - 1]["sha256"] = digest(&bytes).into();
        bad.grids.insert(n, bytes);
        assert!(replay(&bad, review).is_err());
    }
    for key in ["request_sha256", "command", "request_sequence", "file"] {
        let mut invalid = report.clone();
        let event = invalid
            .events
            .iter_mut()
            .find(|v| v["observed"] == "structural_readback")
            .unwrap();
        event[key] = json!("changed");
        assert!(replay(&invalid, review).is_err());
    }
    Ok(())
}

#[test]
fn structural_preflight_requires_two_clean_blanks_and_unchanged_monitoring() -> Result<()> {
    for spare in [0, 7] {
        assert!(VerificationPlan::structure(source()?, spare, Move, Isolation::default()).is_err());
    }
    assert!(VerificationPlan::structure(start(true)?, 8, Move, Isolation::default()).is_err());
    let unsafe_isolation = Isolation {
        h90_slot: Some(2),
        ..Default::default()
    };
    assert!(VerificationPlan::structure(source()?, 8, Move, unsafe_isolation).is_err());
    for fault in [Failure::LiveOutput, Failure::Changed] {
        let mut board = Board::new(Move)?;
        board.receiver = Receiver::new(fault, false)?;
        assert!(Archive::default().run(&mut board).is_err());
        assert_eq!((board.receiver.edits, board.receiver.recalls), (0, 0));
    }
    Ok(())
}

#[test]
fn structural_encoder_rejects_collisions_unexpected_sources_and_active_assignments() -> Result<()> {
    let mut archive = Archive::default();
    archive.run(&mut Board::new(Move)?)?;
    let i = archive
        .events
        .iter()
        .position(|e| e["task"]["change"]["operation"] == "move")
        .unwrap();
    let before = &archive.grids[&i];
    let after = &archive.grids[&(i + 2)];
    let action = Change::Move {
        from: 2,
        to: 4,
        id: 10,
    };
    let (cmd, _) = request(14, 2, action, before)?;
    assert_eq!(cmd, 12);
    compare(2, action, before, after, None)?;
    for wrong in [
        Change::Move {
            from: 2,
            to: 0,
            id: 10,
        },
        Change::Move {
            from: 2,
            to: 2,
            id: 10,
        },
        Change::Move {
            from: 2,
            to: 8,
            id: 10,
        },
        Change::Move {
            from: 4,
            to: 3,
            id: 10,
        },
        Change::Remove {
            column: 2,
            id: 4003,
        },
        Change::Replace {
            column: 2,
            before: 10,
            after: 10,
        },
        Change::Replace {
            column: 2,
            before: 10,
            after: 0,
        },
        Change::Replace {
            column: 2,
            before: 10,
            after: 14000,
        },
    ] {
        assert!(request(14, 2, wrong, before).is_err());
    }
    assert!(request(14, 0, action, before).is_err());
    assert!(request(0, 2, action, before).is_err());
    for fault in 0..6 {
        let mut changed = Preset::decode(before.as_slice())?;
        match fault {
            0 => changed.chains[2].models[2].params[0].scene_mode = true,
            1 => changed.chains[2].models[2].params[0].expression = Some(1),
            2 => changed.bypass[2].columns[2].scene_mode = Some(true),
            3 => changed.chains[2].models[0].sidechain_source_flag = Some(true),
            4 => changed.stomp_mode_assignments.push(Default::default()),
            _ => changed.chains[2].out_portid = 19,
        }
        assert!(request(14, 2, action, &changed.encode_to_vec()).is_err());
    }
    Ok(())
}
