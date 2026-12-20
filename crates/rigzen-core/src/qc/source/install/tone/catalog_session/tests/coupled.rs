use super::*;

fn voices(voicing: bool, midi: bool) -> Result<Catalog> {
    let mut cat = Catalog::from_target(&Catalog::synthetic_multivoicer_repo())?;
    let device = digest(b"synthetic coupled trial");
    let trial = cat.trial(18012)?;
    let p = trial
        .probes
        .first()
        .context("missing ordinary test control")?;
    let observation = Measurement {
        defaults: [(
            p.key.clone(),
            json!({"index":p.index,"insertion_normalized":p.expected}),
        )]
        .into(),
        settings: [(p.key.clone(), json!({"index":p.index}))].into(),
        ..Default::default()
    };
    cat.add_observations(&cat.target_sha()?, &device, [(18012, observation)].into())?;
    cat.record_multivoicer(&device, "VOICING", false, b"forward", false)?;
    if voicing {
        cat.record_multivoicer(&device, "VOICING", false, b"verified direct", true)?;
    }
    if midi {
        cat.record_multivoicer(&device, "MIDI CH", true, b"verified Off", false)?;
    }
    Ok(cat)
}

fn group(catalog: &Catalog, key: &str) -> Result<Draft> {
    let values = catalog.multivoicer_group(key)?.observed;
    draft(catalog, json!({"R1C1":{"id":18012,"controls":values}}))
}

fn blank_group(catalog: &Catalog) -> Result<Draft> {
    draft(catalog, json!({"R1C1":{"id":18012}}))
}

#[test]
fn multivoicer_check_requires_a_verified_reversal_to_offer_explicit_off() -> Result<()> {
    let proven = voices(true, true)?;
    let unproven = voices(false, false)?;
    for (key, writes) in [("VOICING", 5), ("MIDI CH", 1)] {
        for (catalog, verified) in [(&unproven, false), (&proven, true)] {
            let initial = blank_group(catalog)?;
            let enabled = group(catalog, key)?;
            let off = initial.revise(catalog, "R1C1", key, None, json!("Off"))?;
            let active = &enabled.check()?["signal_chain"][0]["coupled_settings"][key];
            let setting = &off.check()?["signal_chain"][0]["coupled_settings"][key];
            assert_eq!(active["scope"], "observed_group");
            assert_eq!(
                setting["scope"],
                if verified {
                    "restore_group"
                } else {
                    "selector_only"
                }
            );
            for row in [active, setting] {
                assert_eq!(row["working_edit_blocked"], !verified);
                assert_eq!(row["reversal_verified"], verified);
            }
            if verified {
                let end = rehearse(catalog, &enabled, &off)?;
                assert_eq!(end["revision_settings_requests"], writes);
                assert_eq!(end["repeat_requests"], 0);
            }
        }
    }
    Ok(())
}

#[test]
fn multivoicer_requires_complete_groups_and_separate_reversal_evidence() -> Result<()> {
    let before = voices(false, false)?;
    let initial = blank_group(&before)?;
    let voicing = group(&before, "VOICING")?;
    assert!(rehearse(&before, &initial, &voicing).is_err());
    let only_midi = voices(false, true)?;
    assert!(rehearse(&only_midi, &initial, &voicing).is_err());
    let both = voices(true, true)?;
    let midi = group(&both, "MIDI CH")?;
    let alone = initial.revise(&both, "R1C1", "MIDI CH", None, json!("1"))?;
    assert!(rehearse(&both, &initial, &alone).is_err());
    assert!(rehearse(&both, &midi, &voicing).is_err());
    assert!(rehearse(&both, &voicing, &midi).is_err());
    for (sound, count) in [(&midi, 1), (&voicing, 5)] {
        let start = rehearse(&both, &initial, sound)?;
        assert_eq!(start["revision_settings_requests"], 1);
        assert_eq!(start["repeat_requests"], 0);
        let end = rehearse(&both, sound, &initial)?;
        assert_eq!(end["revision_settings_requests"], count);
        assert_eq!(end["repeat_requests"], 0);
        assert_eq!(end["collateral_rejected"], true);
        assert_eq!(end["device_writes"], 0);
    }
    let before = Binding::new(&initial, &only_midi, Purpose::Working)?;
    let next = Binding::new(&initial, &both, Purpose::Working)?;
    assert_ne!(before.control_scope()?, next.control_scope()?);
    assert!(before.continuation(&midi, &both, Purpose::Working).is_err());
    Ok(())
}

#[test]
fn multivoicer_requires_explicit_shared_mode_on_every_group_member() -> Result<()> {
    let catalog = voices(true, true)?;
    let binding = Binding::new(&blank_group(&catalog)?, &catalog, Purpose::Working)?;
    let bytes = rehearsal::inserted(&binding)?;
    binding.inspect(&bytes, true)?;
    for key in ["VOICING", "MIDI CH"] {
        for (index, _, _) in catalog.multivoicer_group(key)?.fields {
            let table = compare::numeric_table(&bytes, 0, 0, 18012, index, false)?;
            let mode = table.mode.unwrap().start;
            // Replace the two-byte mode with a valid parameter index. All
            // eight floats are unchanged and still decode as uniform.
            let mut changed = bytes.clone();
            changed[mode - 1..=mode].copy_from_slice(&[48, index.try_into()?]);
            let read = compare::numeric_table(&changed, 0, 0, 18012, index, false)?;
            assert!(read.mode.is_none());
            assert_eq!(read.values, table.values);
            assert!(binding.inspect(&changed, true).is_err());
            assert!(binding.inspect(&changed, false).is_err());
        }
    }
    Ok(())
}

#[test]
fn multivoicer_reverses_in_order_preserving_every_unrelated_user_edit() -> Result<()> {
    let catalog = voices(true, true)?;
    let off = blank_group(&catalog)?;
    let first = Binding::new(&off, &catalog, Purpose::Working)?;
    let bytes = rehearsal::inserted(&first)?;
    let defaults = first.inspect(&bytes, true)?;
    let enabled = first.continuation(&group(&catalog, "VOICING")?, &catalog, Purpose::Working)?;
    let to = Delta::new(&defaults, &defaults, &defaults, &enabled, &bytes, None)?;
    assert_eq!(to.steps.len(), 1);
    let current = enabled.inspect(&to.projected, false)?;
    let (before, manual) = compare::scalar_at(&to.projected, 0, 0, 18012, 32, 0.5)?;
    assert_ne!(before, 0.5);
    let observed = Delta::observed(&enabled, &current, &to.projected, &manual)?;
    let undo = Delta::new(&current, &observed, &defaults, &first, &manual, None)?;
    assert_eq!(undo.steps.len(), 5);
    assert_eq!(
        undo.projected,
        compare::scalar_at(&bytes, 0, 0, 18012, 32, 0.5)?.1
    );
    let mut stage = manual.clone();
    for (index, step) in undo.steps.iter().enumerate() {
        let next = step.project(&first, &stage)?;
        step.compare(&first, &stage, &next)?;
        if index < 4 {
            assert!(first.inspect(&next, false).is_err());
            assert!(undo.steps[index + 1].project(&first, &stage).is_err());
        }
        let wrong = compare::scalar_at(&next, 0, 0, 18012, 32, 0.4)?.1;
        assert!(step.compare(&first, &stage, &wrong).is_err());
        stage = next;
    }
    assert_eq!(stage, undo.projected);
    let stale = compare::scalar_at(&to.projected, 0, 0, 18012, 7, 0.25)?.1;
    assert!(enabled.inspect(&stale, false).is_err());
    let manual_active = Delta::observed(&first, &defaults, &bytes, &to.projected)?;
    let keep = Delta::new(
        &defaults,
        &manual_active,
        &defaults,
        &first,
        &to.projected,
        Some(&catalog),
    )?;
    assert!(keep.steps.is_empty());
    assert_eq!(
        keep.review["pending_manual_changes"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let restored = Delta::observed(&enabled, &current, &to.projected, &bytes)?;
    assert!(restored == defaults);
    Ok(())
}
