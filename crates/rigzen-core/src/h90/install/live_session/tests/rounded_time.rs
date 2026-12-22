//! The Room rig is just a synthetic carrier for an unsynced timing widget.
//! Its two scalars share an exact display. Neither becomes a usable point.
use super::*;
use builder::TimingSample;

#[test]
fn rounded_timing_requires_original_feedback_repeat_two_reads_and_exact_restore() -> Result<()> {
    let rig = Rig::new()?;
    let mut session = trial_session(&rig)?;
    let original = snapshot(&rig.selection.before, None, &[])?;
    let selected = &rig.selection.before.entries[&SLOT];
    let start = TimingSample {
        at: SIZE,
        value: 40.,
        position: 40. / 128.,
        display: " 40 ms",
        subdivision: 7,
    };
    let next = TimingSample {
        value: 39.99,
        position: 0.25,
        ..start
    };
    let frame = |point: TimingSample, marker, changes: &[([u32; 3], f32)]| {
        point.snapshot(&original, &selected.raw, SLOT, marker, changes)
    };
    let feedback =
        |point: TimingSample, keys: &[i32]| point.events(&selected.ids.program, SLOT, keys);
    let initial = frame(start, None, &[])?;
    let moved = frame(next, Some(1), &[])?;
    let back = frame(start, Some(1), &[])?;
    let forward = feedback(next, &[0, 1]);
    let reverse = feedback(start, &[0, 1]);
    session.current = rig.read(&initial)?;
    session.baseline = session.current.working_data.clone();
    session.trials[0].standalone = true;
    session.trials[0].target.control = "Time".into();
    let request =
        session.position_exercise(Some(vec![change("Time", f64::from(next.position))]))?;
    let mut live = session.plan(&request)?;
    let bytes = serde_json::to_vec_pretty(live.review())?;
    live.authorize(&session, &id(&live), &rig.read(&initial)?)?;
    live.next_write()?;
    assert!(live.observe(&forward, &moved, Some(&moved)).is_err());
    assert!(live.next_write().is_err());
    let observe = |p: &LiveSession,
                   events: &[u8],
                   first: &[u8],
                   repeat: Option<&[u8]>|
     -> Result<LiveRevision> {
        let mut replay = p.replay_plan(&request, &bytes)?;
        replay.observe(events, first, repeat)?;
        Ok(replay)
    };
    for keys in [
        &[0][..],
        &[1],
        &[0, 0, 1],
        &[0, 1, 2],
        &[0, 1, 3],
        &[0, 1, 4],
    ] {
        assert!(observe(&session, &feedback(next, keys), &moved, Some(&moved)).is_err());
    }
    for bad in [
        reverse.clone(),
        next.events("other", SLOT, &[0, 1]),
        next.events(&selected.ids.program, SLOT + 1, &[0, 1]),
        forward[..forward.len() - 1].to_vec(),
        [forward.as_slice(), forward.as_slice()].concat(),
    ] {
        assert!(observe(&session, &bad, &moved, Some(&moved)).is_err());
    }
    for bad in [
        frame(
            TimingSample {
                display: "40 ms",
                ..next
            },
            Some(1),
            &[],
        )?,
        frame(
            TimingSample {
                subdivision: 8,
                ..next
            },
            Some(1),
            &[],
        )?,
        frame(next, Some(1), &[(MIX, 21.)])?,
    ] {
        assert!(observe(&session, &forward, &bad, Some(&bad)).is_err());
    }
    assert!(observe(&session, &forward, &moved, None).is_err());
    assert!(observe(&session, &forward, &moved, Some(&back)).is_err());
    // A retained snapshot and even two fresh archives cannot replace a
    // missing original repeat. One full read cannot replace the recheck.
    assert!(
        session
            .replay_plan(&request, &bytes)?
            .rechecked_probe(
                &mut session,
                &forward,
                rig.read(&moved)?,
                &moved,
                rig.read(&moved)?,
                &moved
            )
            .is_err()
    );
    assert!(
        observe(&session, &forward, &moved, Some(&moved))?
            .interrupted(&mut session, rig.read(&moved)?)
            .is_err()
    );
    let wrong = TimingSample {
        position: next.position.next_up(),
        ..next
    };
    let snapped = frame(wrong, Some(1), &[])?;
    let miss = observe(
        &session,
        &feedback(wrong, &[0, 1]),
        &snapped,
        Some(&snapped),
    )?;
    assert!(
        miss.rechecked_position_probe(&mut session, rig.read(&snapped)?, rig.read(&snapped)?)
            .is_err()
    );
    for (first, second) in [(&back, &moved), (&moved, &back), (&back, &back)] {
        let replay = observe(&session, &forward, &moved, Some(&moved))?;
        assert!(
            replay
                .rechecked_position_probe(&mut session, rig.read(first)?, rig.read(second)?)
                .is_err()
        );
    }
    let mut changed_archive = rig.read(&moved)?;
    changed_archive.inventory.manifest = Some(crate::digest(b"different full read"));
    let replay = observe(&session, &forward, &moved, Some(&moved))?;
    assert!(
        replay
            .rechecked_position_probe(&mut session, rig.read(&moved)?, changed_archive)
            .is_err()
    );
    let mut replay = observe(&session, &forward, &moved, Some(&moved))?;
    assert!(replay.observe(&reverse, &back, None).is_err());
    let replay = observe(&session, &forward, &moved, Some(&moved))?;
    let report =
        replay.rechecked_position_probe(&mut session, rig.read(&moved)?, rig.read(&moved)?)?;
    assert_eq!(
        report["probe_difference"]["requested_value_verified"],
        false
    );
    assert_eq!(report["verification"]["steps"][0]["verified"], false);
    assert_eq!(report["verification"]["zero_write_repeats"], 0);
    assert!(session.restore_only && session.pending_position.is_some());
    assert!(session.plan(&request).is_err());
    assert!(session.tone().is_err());
    assert!(session.restored().is_err());
    assert!(session.save_trial(&rig.library).is_err());
    let restore = LiveRequest::Restore {};
    for keys in [&[0][..], &[1], &[0, 1, 3]] {
        assert!(
            session
                .plan(&restore)?
                .observe(&feedback(start, keys), &back, None)
                .is_err()
        );
    }
    let wrong_back = TimingSample {
        value: start.value.next_down(),
        ..start
    };
    assert!(
        session
            .plan(&restore)?
            .observe(
                &feedback(wrong_back, &[0, 1]),
                &frame(wrong_back, Some(1), &[])?,
                None
            )
            .is_err()
    );
    let mut plan = session.plan(&restore)?;
    assert_eq!(plan.len(), 1);
    plan.authorize(&session, &id(&plan), &rig.read(&moved)?)?;
    plan.next_write()?;
    plan.observe(&reverse, &back, None)?;
    let done = plan.finish(&mut session, rig.read(&back)?)?;
    assert_eq!(done["verification"]["working_restored"], true);
    assert!(!session.restore_only && session.pending_position.is_none());
    assert!(session.targets.iter().all(|t| t.address != SIZE));
    assert!(session.inventory_reversals(&[])?.is_empty());
    assert!(
        session
            .plan(&LiveRequest::Change {
                changes: vec![change("Time", f64::from(next.value))]
            })
            .is_err()
    );
    session.restored()?;
    Ok(())
}
