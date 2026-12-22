use super::*;
use crate::h90::install::{RecordedRecall, RestoredLibrary, ReturnEvidence};

const DEST: u8 = 42;

fn recorded(
    selection: Selection<'_>,
    before: &Playlist,
    after: &Playlist,
    snapshot: &[u8],
    events: &[u8],
) -> Result<RecordedRecall> {
    let mut pedal = Selector::new(before, after);
    let id = selection.preview()["selection_id"]
        .as_str()
        .unwrap()
        .to_owned();
    pedal.send(selection, &id)?;
    assert_eq!(pedal.sent.len(), 1);
    Ok(RecordedRecall {
        log: pedal.log,
        read: WorkingObservation::test_capture(before, snapshot.to_vec())?.0,
        snapshot: snapshot.to_vec(),
        events: events.to_vec(),
    })
}

#[test]
fn incomplete_feedback_allows_only_the_evidence_bound_clean_return() -> Result<()> {
    let (base, library) = fixture()?;
    let draft = NativeLibrary::new(&library)?.compile(SOURCE, None)?;
    let initial = LibraryCreation::prepare(&base, &library, SOURCE, DEST, None)?;
    let id = initial.preview()["create_id"].as_str().unwrap().to_owned();
    let mut creation = Probe::new(base.clone(), DEST, "ok");
    initial.authorize(&id, true, true)?.deliver(&mut creation)?;
    let (home, start, left) = observation(&creation.sim.state, 99, &[])?;
    let (selected, clean, right) = observation(&home, DEST, &[])?;
    let first = recorded(
        draft.library_selection(&home, DEST)?,
        &home,
        &selected,
        &clean,
        &right,
    )?;
    let returned = recorded(
        draft.library_return(&home, &first.log, 99)?,
        &selected,
        &home,
        &start,
        &left,
    )?;
    let cycle = draft.closed_library_return(&first, &returned, None, None)?;
    let mut pending = recorded(
        draft.library_audition(&home, DEST, Some(&cycle))?,
        &home,
        &selected,
        &clean,
        &right,
    )?;
    let claim = pending.log.intent.clone();
    let again = WorkingObservation::test_capture(&home, clean.clone())?.0;
    let id_for = |p: &RecordedRecall, marker: &[u8], read: &WorkingObservation| {
        draft
            .return_after_incomplete_feedback(&home, p, 99, &cycle, marker, read)
            .map(|s| s.preview()["selection_id"].as_str().unwrap().to_owned())
    };
    // Neither the original selection nor intact feedback can enter this path.
    assert!(id_for(&first, &first.log.intent, &again).is_err());
    assert!(id_for(&pending, &claim, &again).is_err());
    let cut = |offset: usize| {
        let mut data = right.clone();
        let at = (offset..).find(|&i| data[i] != 0).unwrap();
        data.remove(at);
        data
    };
    pending.events = cut(120);
    let other_id = id_for(&pending, &claim, &again)?;
    pending.events = cut(320);
    let approval = id_for(&pending, &claim, &again)?;
    assert_ne!(other_id, approval);
    assert!(id_for(&pending, &[], &again).is_err());
    assert!(id_for(&pending, &first.log.intent, &again).is_err());
    assert!(id_for(&pending, &claim, &returned.read).is_err());
    pending.log.after.edit_marker = Some(1);
    assert!(id_for(&pending, &claim, &again).is_err());
    pending.log.after = selected.clone();
    pending
        .log
        .after
        .entries
        .insert(7, home.entries[&99].clone());
    assert!(id_for(&pending, &claim, &again).is_err());
    pending.log.after = selected.clone();
    pending.log.before.working_sha256 = crate::digest(b"other home");
    assert!(id_for(&pending, &claim, &again).is_err());
    pending.log.before = home.clone();
    pending.snapshot.push(0);
    assert!(id_for(&pending, &claim, &again).is_err());
    pending.snapshot.pop();
    pending.log.intent.push(b' ');
    assert!(id_for(&pending, &pending.log.intent, &again).is_err());
    pending.log.intent = claim.clone();
    for at in [0, 5, pending.events.len() - 4] {
        pending.events[at] ^= 1;
        assert!(id_for(&pending, &claim, &again).is_err());
        pending.events[at] ^= 1;
    }
    let witness = pending.events.clone();
    for bad in [
        &[][..],
        &left,
        right.split_inclusive(|v| *v == 0xf7).next().unwrap(),
    ] {
        pending.events = bad.to_vec();
        assert!(id_for(&pending, &claim, &again).is_err());
    }
    pending.events = witness.clone();
    assert!(
        pending
            .log
            .selection_receipt(DEST, Some((&pending.snapshot, &pending.events)))
            .is_err()
    );
    let plan =
        || draft.return_after_incomplete_feedback(&home, &pending, 99, &cycle, &claim, &again);
    assert!(
        draft
            .return_after_incomplete_feedback(&home, &pending, DEST, &cycle, &claim, &again)
            .is_err()
    );
    assert!(
        plan()?
            .deliver(&approval, true, true, true, |_| panic!())
            .is_err()
    );
    for (id, muted, clean, isolated) in [
        (&other_id, true, true, true),
        (&approval, false, true, true),
        (&approval, true, false, true),
        (&approval, true, true, false),
    ] {
        assert!(
            plan()?
                .return_after_incomplete_feedback(id, muted, clean, isolated, |_| panic!())
                .is_err()
        );
    }
    let execute = |pedal: &mut Selector| {
        plan()?.return_after_incomplete_feedback(&approval, true, true, true, |permit| {
            permit.deliver(pedal)
        })
    };
    let mut stale = Selector::new(&selected, &home);
    stale.check.working_sha256 = crate::digest(b"stale destination");
    assert!(execute(&mut stale).is_err() && stale.sent.is_empty());
    let mut wrong = Selector::new(&selected, &home);
    wrong.log.after.working_sha256 = crate::digest(b"changed home");
    assert!(execute(&mut wrong).is_err() && wrong.sent.len() == 1);
    let mut pedal = Selector::new(&selected, &home);
    execute(&mut pedal)?;
    assert_eq!(pedal.sent.len(), 1);
    let checked = plan()?.verify(&pedal.log)?;
    assert_eq!(checked["clean_return_verified"], true);
    assert_eq!(checked["outward_feedback_verified"], false);
    assert_eq!(checked["outward_recall_verified"], false);
    assert_eq!(pending.events, witness);
    let recovery = RecordedRecall {
        log: pedal.log,
        ..returned
    };
    assert!(
        draft
            .closed_library_return(&pending, &recovery, None, Some(&cycle))
            .is_err()
    );
    Ok(())
}

#[test]
fn stopped_position_discard_requires_separate_consent_and_exact_clean_home() -> Result<()> {
    let (base, library) = fixture()?;
    let draft = NativeLibrary::new(&library)?.compile(SOURCE, None)?;
    let initial = LibraryCreation::prepare(&base, &library, SOURCE, DEST, None)?;
    let id = initial.preview()["create_id"].as_str().unwrap().to_owned();
    let mut creation = Probe::new(base.clone(), DEST, "ok");
    initial.authorize(&id, true, true)?.deliver(&mut creation)?;
    let (home, start, left) = observation(&creation.sim.state, 99, &[])?;
    let (selected, clean, right) = observation(&home, DEST, &[])?;
    let first = recorded(
        draft.library_selection(&home, DEST)?,
        &home,
        &selected,
        &clean,
        &right,
    )?;
    let back = draft.library_return(&home, &first.log, 99)?;
    let ordinary = back.preview()["selection_id"].as_str().unwrap().to_owned();
    let returned = recorded(back, &selected, &home, &start, &left)?;
    let mut marked = selected.clone();
    marked.edit_marker = Some(1);
    marked.working_sha256 = crate::digest(b"stopped position");
    let proof = RestoredLibrary {
        playlist: marked.clone(),
        selection_id: draft.library_selection(&home, DEST)?.preview()["selection_id"]
            .as_str()
            .unwrap()
            .into(),
        evidence: ReturnEvidence::InterruptedPosition(crate::digest(b"synthetic position report")),
    };
    assert!(
        draft
            .closed_library_return(&first, &returned, Some(&proof), None)
            .is_err()
    );
    let review = || draft.library_restored_return(&home, &first.log, 99, &proof);
    let approval = review()?.preview()["selection_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(approval, ordinary);
    assert_eq!(review()?.preview()["working_restored"], false);
    assert!(
        review()?
            .deliver(&approval, true, true, true, |_| panic!())
            .is_err()
    );
    assert!(
        review()?
            .discard_interrupted_pre_delay(&approval, true, true, |_| panic!())
            .is_err()
    );
    for (id, muted, isolated) in [
        (&ordinary, true, true),
        (&approval, false, true),
        (&approval, true, false),
    ] {
        assert!(
            review()?
                .discard_interrupted_position(id, muted, isolated, |_| panic!())
                .is_err()
        );
    }
    let execute = |pedal: &mut Selector| {
        review()?
            .discard_interrupted_position(&approval, true, true, |permit| permit.deliver(pedal))
    };
    let mut stale = Selector::new(&marked, &home);
    stale.check.working_sha256 = crate::digest(b"unrelated change");
    assert!(execute(&mut stale).is_err() && stale.sent.is_empty());
    let mut collateral = Selector::new(&marked, &home);
    collateral
        .log
        .before
        .entries
        .insert(2, selected.entries[&DEST].clone());
    assert!(execute(&mut collateral).is_err() && collateral.sent.is_empty());
    let mut changed = Selector::new(&marked, &home);
    changed.log.after.working_sha256 = crate::digest(b"wrong home");
    assert!(execute(&mut changed).is_err() && changed.sent.len() == 1);
    let mut clean = Selector::new(&marked, &home);
    execute(&mut clean)?;
    assert_eq!(clean.sent.len(), 1);
    let checked = review()?.verify(&clean.log)?;
    assert_eq!(checked["working_restored"], false);
    assert_eq!(checked["clean_return_verified"], true);
    clean.log.intent.push(b' ');
    assert!(review()?.verify(&clean.log).is_err());
    Ok(())
}

#[test]
fn repeated_audition_requires_both_legs_and_starts_a_distinct_session() -> Result<()> {
    let (base, library) = fixture()?;
    let draft = NativeLibrary::new(&library)?.compile(SOURCE, None)?;
    let initial = LibraryCreation::prepare(&base, &library, SOURCE, DEST, None)?;
    let id = initial.preview()["create_id"].as_str().unwrap().to_owned();
    let mut creation = Probe::new(base.clone(), DEST, "ok");
    initial.authorize(&id, true, true)?.deliver(&mut creation)?;
    let (home, start, left) = observation(&creation.sim.state, 99, &[])?;
    let (selected, clean, right) = observation(&home, DEST, &[])?;
    let original = draft.library_selection(&home, DEST)?;
    let original_id = original.preview()["selection_id"].clone();
    let first = recorded(original, &home, &selected, &clean, &right)?;
    let back = draft.library_return(&home, &first.log, 99)?;
    let back_id = back.preview()["selection_id"].clone();
    let mut returned = recorded(back, &selected, &home, &start, &left)?;
    let cycle = draft.closed_library_return(&first, &returned, None, None)?;
    let repeat = || draft.library_audition(&home, DEST, Some(&cycle));
    let id = repeat()?.preview()["selection_id"].clone();
    assert_ne!(id, original_id);
    assert_ne!(id, back_id);
    assert_eq!(repeat()?.preview()["library_save"]["after_return"], back_id);
    assert_eq!(repeat()?.preview()["selection_id"], id);
    assert_eq!(
        draft.library_selection(&home, DEST)?.preview()["selection_id"],
        original_id
    );
    assert!(repeat()?.verify(&first.log).is_err());
    let mut stale = Selector::new(&home, &selected);
    assert!(
        stale
            .send(repeat()?, original_id.as_str().unwrap())
            .is_err()
    );
    assert!(stale.sent.is_empty());
    let second = recorded(repeat()?, &home, &selected, &clean, &right)?;
    assert!(draft.library_return(&home, &second.log, 99).is_err());
    let read = || WorkingObservation::test_capture(&home, clean.clone()).map(|v| v.0);
    assert!(draft.live_session(&second.log, read()?).is_err());
    let session = draft.audition_session(&second.log, read()?, Some(&cycle))?;
    assert_eq!(session.controls()?["selection_id"], id);
    assert_eq!(session.controls()?["revision_id"], id);
    let second_back = draft.audition_return(&home, &second.log, 99, None, Some(&cycle))?;
    assert_ne!(second_back.preview()["selection_id"], back_id);
    let later = recorded(second_back, &selected, &home, &start, &left)?;
    let next = draft.closed_library_return(&second, &later, None, Some(&cycle))?;
    assert_ne!(
        draft.library_audition(&home, DEST, Some(&next))?.preview()["selection_id"],
        id
    );
    assert!(
        draft
            .closed_library_return(&first, &later, None, None)
            .is_err()
    );
    assert!(
        draft
            .closed_library_return(&second, &returned, None, Some(&cycle))
            .is_err()
    );
    let mut changed = home.clone();
    changed.working_sha256 = crate::digest(b"different home");
    assert!(
        draft
            .library_audition(&changed, DEST, Some(&cycle))
            .is_err()
    );
    assert!(draft.library_audition(&home, 99, Some(&cycle)).is_err());
    let discarded = RestoredLibrary {
        playlist: selected,
        selection_id: original_id.as_str().unwrap().into(),
        evidence: ReturnEvidence::InterruptedPreDelay(crate::digest(b"stopped")),
    };
    assert!(
        draft
            .closed_library_return(&first, &returned, Some(&discarded), None)
            .is_err()
    );
    returned.events.clear();
    assert!(
        draft
            .closed_library_return(&first, &returned, None, None)
            .is_err()
    );
    Ok(())
}
