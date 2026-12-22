use super::*;

fn verified() -> Result<Catalog> {
    let mut c = Catalog::from_target(&verification_catalog())?;
    let digest = c.target_sha()?;
    let unit = crate::digest(b"synthetic");
    let mut trial = c.trial(37)?;
    trial.probes.clear();
    trial.bypass_test = true;
    c.record_scene_bypass(&digest, &unit, &trial)?;
    c.record_inserted_bypass(37, false);
    let proof = Measurement {
        bypass: true,
        defaults: [(LEVEL.into(), json!({"index":0,"insertion_normalized":0.25}))].into(),
        settings: [(LEVEL.into(), json!({"index":0}))].into(),
    };
    c.add_observations(&digest, &unit, [(37, proof)].into())?;
    Ok(c)
}

fn base(c: &Catalog) -> Result<Draft> {
    draft(c, json!({"R1C3":{"id":37}}))
}

#[test]
fn generated_active_scene_bypass_rejects_a_bypassed_insertion() -> Result<()> {
    let c = verified()?;
    let draft = base(&c)?.revise(&c, "R1C3", "bypass", Some('B'), json!(true))?;
    let bound = Binding::new(&draft, &c, Purpose::Working)?;
    let inserted = rehearsal::inserted(&bound)?;
    bound.inspect(&inserted, true)?;
    let mut wrong = Preset::decode(inserted.as_slice())?;
    for mask in &mut wrong.bypass[0].columns[2].scenes {
        mask.bypass = true;
    }
    assert!(bound.inspect(&wrong.encode_to_vec(), true).is_err());
    Ok(())
}

#[test]
fn generated_scene_bypass_uses_boolean_maps_through_revision_copy_and_inheritance() -> Result<()> {
    let c = verified()?;
    let start = base(&c)?;
    let adjust = |scene, value| start.revise(&c, "R1C3", "bypass", Some(scene), value);
    let edited = adjust('B', json!(true))?;
    let yaml = b"format: rigzen.tone\nversion: 1\nname: Test\nblocks:\n  R1C3: {id: 37, bypass: {B: true}}\n";
    assert_eq!(Draft::parse(yaml, &c)?.id()?, edited.id()?);
    let review = rehearse(&c, &start, &edited)?;
    assert_eq!(review["revision_requests"], 4);
    assert_eq!(review["repeat_requests"], 0);
    let copied = edited.revise(&c, "scenes", "copy", Some('H'), json!("B"))?;
    assert_eq!(
        copied.doc.blocks["R1C3"].bypass,
        Some(json!({"B":true,"H":true}))
    );
    assert_eq!(rehearse(&c, &edited, &copied)?["revision_requests"], 3);
    let inherited = copied.revise(&c, "R1C3", "bypass", Some('H'), json!({"inherit":true}))?;
    assert_eq!(inherited.id()?, edited.id()?);
    let empty = inherited.revise(&c, "R1C3", "bypass", Some('B'), json!({"inherit":true}))?;
    assert_eq!(empty.doc.blocks["R1C3"].bypass, Some(json!({})));
    assert_eq!(rehearse(&c, &inherited, &empty)?["revision_requests"], 3);
    assert!(rehearse(&c, &empty, &start).is_err());
    assert!(rehearse(&measured("synthetic", 0.25)?, &start, &edited).is_err());
    for (letter, value) in [('I', json!(true)), ('A', json!("true")), ('A', json!(1))] {
        assert!(adjust(letter, value).is_err());
    }
    assert!(
        start
            .revise(&c, "R1C3", LEVEL, Some('A'), json!(2))
            .is_err()
    );
    assert!(edited.isolated_settings().is_err());
    let shared = start.revise(&c, "R1C3", "bypass", None, json!(true))?;
    let scene = shared.revise(&c, "R1C3", "bypass", Some('A'), json!(false))?;
    assert_eq!(scene.doc.blocks["R1C3"].bypass.as_ref().unwrap()["H"], true);
    assert_eq!(rehearse(&c, &shared, &scene)?["revision_requests"], 2);
    Ok(())
}

#[test]
fn generated_bypass_changes_one_scene_preserves_manual_edits_and_rejects_drift() -> Result<()> {
    let c = verified()?;
    let first = base(&c)?.revise(&c, "R1C3", "bypass", Some('A'), json!(true))?;
    let bound = Binding::new(&first, &c, Purpose::Working)?;
    let insertion = rehearsal::inserted(&bound)?;
    let defaults = bound.inspect(&insertion, true)?;
    let initial = Delta::new(
        &defaults,
        &defaults,
        &defaults,
        &bound,
        &insertion,
        Some(&c),
    )?;
    assert_eq!(initial.steps.len(), 2);
    let expected = &initial.projected;
    let mut grid = Preset::decode(insertion.as_slice())?;
    grid.bypass[0].columns[2].scene_mode = Some(true);
    grid.bypass[0].columns[2].scenes[0].bypass = true;
    assert_eq!(grid.encode_to_vec(), *expected);
    let prior = bound.inspect(expected, false)?;
    grid.bypass[0].columns[2].scenes[5].bypass = true;
    grid.chains[0].models[2].params[0]
        .param_values
        .fill(ParamValue::from_float(0.0625));
    let fresh = grid.encode_to_vec();
    let current = Delta::observed(&bound, &prior, expected, &fresh)?;
    let next = first.revise(&c, "R1C3", "bypass", Some('H'), json!(true))?;
    let target = bound.continuation(&next, &c, Purpose::Working)?;
    let delta = Delta::new(&prior, &current, &defaults, &target, &fresh, Some(&c))?;
    assert_eq!(delta.review["scene_selections"], json!(["H", "A"]));
    assert_eq!(delta.review["request_count"], 3);
    assert_eq!(delta.review["changes"][0]["scene"], "H");
    assert_eq!(
        delta.review["pending_manual_changes"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    grid.bypass[0].columns[2].scenes[7].bypass = true;
    assert_eq!(grid.encode_to_vec(), delta.projected);
    let adopted = Draft::parse(
        delta.review["manual_revision"]["yaml"]
            .as_str()
            .unwrap()
            .as_bytes(),
        &c,
    )?;
    let adopt = target.continuation(&adopted, &c, Purpose::Working)?;
    let repeat = Delta::new(
        &target.requested(&defaults),
        &delta.result,
        &defaults,
        &adopt,
        &delta.projected,
        Some(&c),
    )?;
    assert!(repeat.steps.is_empty());
    let conflicting = next.revise(&c, "R1C3", LEVEL, None, json!(4))?;
    let conflict = bound.continuation(&conflicting, &c, Purpose::Working)?;
    let blocked = Delta::new(&prior, &current, &defaults, &conflict, &fresh, Some(&c))?;
    assert_eq!(blocked.review["can_apply"], false);
    assert_eq!(blocked.review["request_count"], 0);
    grid.bypass[0].columns[2].scenes[1].bypass = true;
    assert!(
        delta.steps[1]
            .compare(&target, &fresh, &grid.encode_to_vec())
            .is_err()
    );
    for fault in 0..3 {
        let mut wrong = Preset::decode(insertion.as_slice())?;
        let model = &mut wrong.chains[0].models[2];
        match fault {
            0 => {
                model.params.pop();
            }
            1 => model.params[2].param_values[1] = ParamValue::from_float(0.3),
            _ => wrong.bypass[0].columns[2].scenes[2].bypass = true,
        }
        assert!(
            initial.steps[0]
                .project(&bound, &wrong.encode_to_vec())
                .is_err()
        );
    }
    Ok(())
}
