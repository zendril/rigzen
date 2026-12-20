//! A named slot may lose its dirty marker on the exact inverse. A scratch
//! update never receives this permission.
use super::*;

fn knob() -> Result<(Catalog, Draft, Reopened)> {
    let (c, original, s) = open()?;
    let prior = fresh(s.current(), 57);
    let altered = original.revise(&c, "R3C2", LEVEL, None, json!(-6))?;
    let mut after = fresh(&prior, 59);
    after.state.dirty = true;
    mutate(&mut after, |p| {
        p.chains[2].models[1].params[0]
            .param_values
            .fill(ParamValue::from_float(0.0625))
    })?;
    let mut change = s.preview(&altered, &c, fresh(&prior, 57))?;
    assert_eq!(change.count(), 1);
    let id = change.review()["preview_id"].as_str().unwrap().to_owned();
    change.begin(&id, fresh(&prior, 58))?;
    assert!(!change.projects_original()?);
    change.accept(fresh(&after, 59))?;
    let (session, _) = change.finish(fresh(&after, 60))?;
    Ok((c, original, session))
}

fn repeat(s: Reopened, original: &Draft, c: &Catalog) -> Result<()> {
    let restored = fresh(s.current(), 80);
    assert_eq!(s.current().working_grid(), s.original().working_grid());
    assert!(!restored.dirty());
    let change = s.preview(original, c, fresh(&restored, 81))?;
    assert_eq!(change.count(), 0);
    let id = change.review()["preview_id"].as_str().unwrap().to_owned();
    let (s, report) = change.verify(
        &id,
        |i| {
            assert_eq!(i, 0);
            Ok(fresh(&restored, 82))
        },
        fresh(&restored, 83),
    )?;
    assert_eq!(report["request_count"], 0);
    assert_eq!(s.status()?["dirty"], false);
    assert!(VariationPlan::new(s, original, c, ALT, TITLE, Isolation::default()).is_err());
    Ok(())
}

#[test]
fn last_knob_inverse_can_clear_dirty_and_repeat_without_writes() -> Result<()> {
    let (c, original, s) = knob()?;
    let source = fresh(s.original(), 63);
    let current = fresh(s.current(), 61);
    let mut change = s.preview(&original, &c, fresh(&current, 61))?;
    assert_eq!(change.count(), 1);
    let id = change.review()["preview_id"].as_str().unwrap().to_owned();
    change.begin(&id, fresh(&current, 62))?;
    assert!(change.projects_original()?);
    change.accept(fresh(&source, 63))?;
    let (s, _) = change.finish(fresh(&source, 64))?;
    repeat(s, &original, &c)
}

#[test]
fn restoring_scene_b_can_clear_on_the_knob_the_return_to_a_or_the_independent_read() -> Result<()> {
    for clear_on in [2, 3, 4] {
        let (c, d, s) = edited()?;
        let original = d.revise(&c, MIX, "LEVEL A (dB)", Some('B'), json!(-4))?;
        let before = fresh(s.current(), 63);
        let source = fresh(s.original(), 68);
        let change = s.preview(&original, &c, fresh(&before, 63))?;
        assert_eq!(change.review()["scene_selections"], json!(["B", "A"]));
        assert_eq!(change.count(), 3);
        let id = change.review()["preview_id"].as_str().unwrap().to_owned();
        let (s, _) = change.verify(
            &id,
            |i| {
                let mut grid = fresh(if i < 2 { &before } else { &source }, 64 + i as u64);
                grid.state.active_scene = u8::from(matches!(i, 1 | 2));
                grid.state.dirty = i < clear_on;
                Ok(grid)
            },
            fresh(&source, 68),
        )?;
        repeat(s, &original, &c)?;
    }
    Ok(())
}

#[test]
fn independent_clean_reversion_requires_the_saved_grid_and_cannot_skip_an_approved_change()
-> Result<()> {
    let (c, d, s) = knob()?;
    let original = fresh(s.original(), 62);
    let observed = s.preview(&d, &c, fresh(&original, 61))?;
    assert_eq!(observed.count(), 0);
    let id = observed.review()["preview_id"].as_str().unwrap().to_owned();
    let (s, _) = observed.verify(&id, |_| Ok(fresh(&original, 62)), fresh(&original, 63))?;
    repeat(s, &d, &c)?;

    let (c, d, s) = knob()?;
    let mut unexpected = fresh(s.current(), 61);
    unexpected.state.dirty = false;
    assert!(s.preview(&d, &c, unexpected).is_err());

    let (c, d, s) = knob()?;
    let mut unexpected = fresh(s.original(), 63);
    let before = fresh(s.current(), 61);
    let changed = d.revise(&c, "R3C2", LEVEL, None, json!(-3))?;
    let mut update = s.preview(&changed, &c, fresh(&before, 61))?;
    let id = update.review()["preview_id"].as_str().unwrap().to_owned();
    update.begin(&id, fresh(&before, 62))?;
    // A premature clean restore must not replace the approved -3 dB.
    assert!(update.accept(fresh(&unexpected, 63)).is_err());
    mutate(&mut unexpected, |p| {
        p.chains[2].models[1].params[0]
            .param_values
            .fill(ParamValue::from_float(0.140625))
    })?;
    // Even an exact projected edit cannot clear dirty away from the source.
    assert!(update.accept(fresh(&unexpected, 63)).is_err());
    unexpected.state.dirty = true;
    update.accept(fresh(&unexpected, 63))?;
    unexpected.state.dirty = false;
    assert!(update.finish(fresh(&unexpected, 64)).is_err());
    Ok(())
}

#[test]
fn named_poll_accepts_delayed_scene_and_inverse_but_rejects_selection_or_marker_drift() -> Result<()>
{
    let (_, _, s) = open()?;
    let pos = || Position {
        folder: "local".into(),
        index: Some(u32::from(POS)),
        ..Default::default()
    };
    let poll = |before: &CreatedGrid, next, restored, sequence: &[(u32, bool)]| {
        let mut sequence = sequence.iter();
        reopened::wait_named(&pos(), before, next, restored, || {
            let &(scene, changed) = sequence.next().context("unexpected extra poll")?;
            Ok((pos(), scene, changed))
        })?;
        ensure!(sequence.next().is_none(), "ended polling too soon");
        Ok::<_, anyhow::Error>(())
    };
    let clean = s.current();
    poll(clean, 'B', true, &[(0, false), (0, false), (1, false)])?;
    poll(clean, 'A', false, &[(0, false), (0, true)])?;
    assert!(poll(clean, 'B', true, &[(2, false)]).is_err());
    assert!(poll(clean, 'B', true, &[(1, true)]).is_err());
    assert!(
        reopened::wait_named(&pos(), clean, 'B', true, || Ok((
            Position {
                index: Some(0),
                ..pos()
            },
            1,
            false
        )))
        .is_err()
    );
    let (_, _, edited) = knob()?;
    let dirty = edited.current();
    assert!(poll(dirty, 'A', false, &[(0, false)]).is_err());
    assert!(poll(dirty, 'B', false, &[(0, false)]).is_err());
    poll(dirty, 'A', true, &[(0, true), (0, false)])?;
    let mut scene_b = fresh(clean, 93);
    scene_b.state.active_scene = 1;
    poll(&scene_b, 'A', true, &[(1, false), (0, false)])?;
    Ok(())
}
