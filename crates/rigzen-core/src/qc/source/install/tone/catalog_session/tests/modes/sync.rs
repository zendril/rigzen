use super::*;
use crate::qc::source::repository::tests::{SYNC_XML, synthetic_repo};

fn paired(xml: &str, active: &str, inactive: &str) -> Result<Catalog> {
    let mut book = measure_id(&synthetic_repo(xml), 6001, None)?;
    book.record_active_pairs(active, vec![(6001, 0, 2)]);
    book.record_activated_pairs(inactive, vec![(6001, 0, 1)]);
    Ok(book)
}

#[test]
fn sync_foreign_child_or_extra_dependency_is_ineligible() -> Result<()> {
    for index in 0..3 {
        let mut partial = measure_id(&synthetic_repo(SYNC_XML), 6001, Some(index))?;
        partial.record_active_pairs("same", vec![(6001, 0, 2)]);
        partial.record_activated_pairs("same", vec![(6001, 0, 1)]);
        assert!(partial.sync_scene_probes(6001).is_err());
    }
    let mut missing = measure_id(&synthetic_repo(SYNC_XML), 6001, None)?;
    assert!(missing.sync_scene_probes(6001).is_err());
    missing.record_active_pairs("same", vec![(6001, 0, 2)]);
    assert!(missing.sync_scene_probes(6001).is_err());
    missing.record_activated_pairs("same", vec![(6001, 3, 1), (6002, 0, 1)]);
    assert!(missing.sync_scene_probes(6001).is_err());
    assert!(
        paired(SYNC_XML, "first", "foreign")?
            .sync_scene_probes(6001)
            .is_err()
    );
    assert!(
        paired(SYNC_XML, "same", "same")?
            .sync_scene_probes(6001)
            .is_ok()
    );
    for (from, to) in [
        (r#"name="Unused""#, r#"name="Unused" toggleOff="0""#),
        (r#"name="Unused""#, r#"name="Unused" toggleOn="2""#),
        (r#"name="Unused""#, r#"name="Unused" linkedSceneMode="0""#),
        (r#"toggleOff="0""#, r#"toggleOff="0,3""#),
        ("DELAY TIME", "DUAL TIME"),
        ("1/4", "1/4DT"),
        ("SYNC NOTE", "COLOR"),
    ] {
        let changed = SYNC_XML.replace(from, to);
        assert!(
            paired(&changed, "same", "same")
                .and_then(|book| book.sync_scene_probes(6001))
                .is_err(),
            "{from} -> {to}"
        );
    }
    Ok(())
}

#[test]
fn sync_scene_keeps_note_and_time_shared_and_requires_explicit_proof() -> Result<()> {
    let mut book = paired(SYNC_XML, "same", "same")?;
    let start = draft(&book, json!({"R1C1":{"id":6001}}))?;
    let assign = |cat: &Catalog| start.revise(cat, "R1C1", "SYNC", Some('A'), json!(true));
    assert!(assign(&book).is_err());
    let mut trial = book.trial(6001)?;
    trial.probes = book.sync_scene_probes(6001)?.0;
    assert!(
        book.record_sync_scene(&book.target_sha()?, &digest(b"other"), &trial)
            .is_err()
    );
    book.record_sync_scene(&book.target_sha()?, &digest(b"synthetic"), &trial)?;
    let next = assign(&book)?;
    let mut alternate = paired(SYNC_XML, "same", "same")?;
    assert!(Binding::new(&next, &alternate, Purpose::Working).is_err());
    alternate.record_scene_trial(&alternate.target_sha()?, &digest(b"synthetic"), 6001, 0)?;
    assert!(Binding::new(&next, &alternate, Purpose::Working).is_err());
    for (key, value) in [("SYNC NOTE", json!("1/2")), ("DELAY TIME (ms)", json!(320))] {
        for scope in [None, Some('A')] {
            assert!(
                next.revise(&book, "R1C1", key, scope, value.clone())
                    .and_then(|x| Binding::new(&x, &book, Purpose::Working))
                    .is_err()
            );
        }
    }
    let base = Binding::new(&start, &book, Purpose::Working)?;
    let inserted = rehearsal::inserted(&base)?;
    let defaults = base.inspect(&inserted, true)?;
    let bound = base.continuation(&next, &book, Purpose::Working)?;
    let delta = Delta::new(&defaults, &defaults, &defaults, &bound, &inserted, None)?;
    assert_eq!(delta.steps.len(), 2);
    let after = bound.inspect(&delta.projected, false)?;
    assert!(
        Delta::new(&after, &after, &defaults, &bound, &delta.projected, None)?
            .steps
            .is_empty()
    );
    for key in ["SYNC", "SYNC NOTE", "DELAY TIME (ms)"] {
        let mut drift = defaults.clone();
        drift.insert(
            (Slot::cell(0, 0), Key::Numeric(key.into(), None)),
            Raw::Number(1f32.to_bits()),
        );
        assert!(Delta::new(&defaults, &drift, &defaults, &bound, &inserted, None).is_err());
        assert!(Delta::new(&drift, &drift, &defaults, &bound, &inserted, None).is_err());
    }
    for i in [1, 2] {
        let mut changed = crate::qc::decode_binary(&delta.projected)?;
        changed.chains[0].models[0].params[i]
            .param_values
            .fill(ParamValue::from_float(1.));
        assert!(bound.inspect(&changed.encode_to_vec(), false).is_err());
        let mut scene = crate::qc::decode_binary(&delta.projected)?;
        scene.chains[0].models[0].params[i].scene_mode = true;
        assert!(bound.inspect(&scene.encode_to_vec(), false).is_err());
    }
    // Existing child scenes remain available with their fixed shared parent.
    book.record_scene_trial(&book.target_sha()?, &digest(b"synthetic"), 6001, 2)?;
    let time = start.revise(&book, "R1C1", "DELAY TIME (ms)", Some('A'), json!(220))?;
    assert!(Binding::new(&time, &book, Purpose::Working).is_ok());
    assert!(
        time.revise(&book, "R1C1", "SYNC", Some('A'), json!(true))
            .and_then(|x| Binding::new(&x, &book, Purpose::Working))
            .is_err()
    );
    Ok(())
}
