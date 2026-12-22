use super::*;
use crate::qc::{source::repository::tests::sidechain_trial_catalog, sweep::Isolation};

fn raw(sink: u32) -> Result<(Catalog, Draft, Preset)> {
    let (mut cat, draft, mut p) = fixture_with(sink, &sidechain_trial_catalog(None))?;
    cat.bind_review(b"placement model trial", b"events");
    if matches!(sink, 16011 | 16012) {
        let input = &mut p.chains[0].models[2].params[5];
        input.expression = Some(0);
        input.expression_min = Some(0.);
        input.expression_max = Some(1.);
        input.param_values = vec![ParamValue::from_float(0.5); 8];
    }
    Ok((cat, draft, p))
}

fn read(t: u64, position: u8, dirty: bool, raw: &[u8]) -> Result<VacantGrid> {
    VacantGrid::example(
        t,
        position,
        dirty,
        super::super::super::tests::listing(),
        &sidechain_trial_catalog(None),
        raw.to_vec(),
    )
}

fn initial(cat: &Catalog, d: &Draft, bytes: &[u8]) -> Result<Session> {
    let bound = Binding::new(d, cat, Purpose::Working)?;
    let actual = bound.inspect(bytes, true)?;
    Ok(Session {
        history: History {
            baseline: read(1, 4, false, &rehearsal::blank(true)?.encode_to_vec())?,
            defaults: actual.clone(),
            start_id: digest(b"trial start"),
            last_structure: None,
            revision: 1,
        },
        current: read(2, 7, true, bytes)?,
        actual,
        bound,
        pending: json!([]),
        manual_revision: None,
    })
}

#[test]
fn qualification_rebuilds_only_the_original_ordered_inputs() -> Result<()> {
    let (mut cat, d, p) = raw(16011)?;
    let trial =
        initial(&cat, &d, &p.encode_to_vec())?.sidechain_trial(&cat, Isolation::default())?;
    let mut loaded = Catalog::from_target(&sidechain_trial_catalog(None))?;
    loaded.bind_review(b"other", b"events");
    assert!(SidechainTrial::evidence_indices(&loaded, trial.review()).is_err());
    loaded.bind_review(b"placement model trial", b"events");
    assert_eq!(
        SidechainTrial::evidence_indices(&loaded, trial.review())?,
        vec![1]
    );
    cat.bind_review(b"other", b"events");
    let trial =
        initial(&cat, &d, &p.encode_to_vec())?.sidechain_trial(&cat, Isolation::default())?;
    assert_eq!(
        SidechainTrial::evidence_indices(&loaded, trial.review())?,
        vec![1, 0]
    );
    let mut changed = trial.review().clone();
    changed["model_trials_sha256"][1] = trial.review()["model_trials_sha256"][0].clone();
    assert!(SidechainTrial::evidence_indices(&loaded, &changed).is_err());
    Ok(())
}

#[test]
fn four_exact_trials_are_discard_only_and_replay_every_observation() -> Result<()> {
    for (sink, index) in [(16011, 4), (16012, 4), (18012, 51), (30001, 37)] {
        let (cat, d, mut p) = raw(sink)?;
        let before = p.encode_to_vec();
        let ordinary = d.revise(&cat, "R1C3", "sidechain", None, json!("R1C1"))?;
        let session = initial(&cat, &d, &before)?;
        assert!(session.preview_cached(&ordinary, &cat).is_err());
        assert!(scope(&cat, sink).is_none());
        let plan = || initial(&cat, &d, &before)?.sidechain_trial(&cat, Isolation::default());
        let preview = plan()?;
        assert_eq!(preview.review()["request_count"], 2);
        assert_eq!(preview.review()["permits_save"], false);
        assert_eq!(preview.review()["selector_index"], index);
        let id = preview.review()["build_id"].as_str().unwrap().to_owned();
        let fresh = read(3, 7, true, &before)?;
        assert!(plan()?.authorize("stale", &fresh).is_err());
        let mut permit = preview.authorize(&id, &fresh)?;
        enable(&mut p);
        let active = p.encode_to_vec();
        let observed = |i: usize| {
            read(
                4 + i as u64,
                7,
                true,
                if i == 1 { &active } else { &before },
            )
        };
        permit.begin(observed(0)?)?;
        let record = permit.record()?;
        for (n, value) in [(1, 1.0), (2, 0.0)] {
            let (_, packet) = permit.request(n)?;
            wire::match_scalar(&packet, n, 0, 2, index, value)?;
            permit.accept(observed(n as usize)?)?;
        }
        let result = serde_json::to_vec_pretty(&permit.completed_report()?)?;
        let proof = plan()?.verify(&record, &result, observed, observed(3)?)?;
        assert_eq!(proof.receipt()["original_working_bytes_restored"], true);
        assert_eq!(proof.receipt()["repeat_request_counts"], json!([0, 0]));
        assert_eq!(proof.status()?["saved"], false);
        let discard = proof.discard(&d, Isolation::default())?;
        let intent = serde_json::to_vec_pretty(discard.review())?;
        let last = observed(4)?;
        let returned = read(9, 4, false, &rehearsal::blank(true)?.encode_to_vec())?;
        let discard_id = discard.review()["discard_id"].as_str().unwrap().to_owned();
        let receipt =
            serde_json::to_vec_pretty(&discard.authorize(&discard_id)?.verify(&last, &returned)?)?;
        let (mut loaded, _, _) = raw(sink)?;
        loaded.bind_review(b"independent scene trial", b"events");
        let restored = || plan()?.verify(&record, &result, observed, observed(3)?);
        for (a, b) in [
            (observed(3)?, observed(5)?),
            (observed(5)?, observed(4)?),
            (observed(4)?, observed(4)?),
            (read(8, 7, true, &active)?, observed(5)?),
            (observed(4)?, read(9, 7, true, &active)?),
            (observed(4)?, read(9, 7, false, &before)?),
            (observed(4)?, read(9, 8, true, &before)?),
        ] {
            assert!(restored()?.recheck_for_discard(a, b).is_err());
        }
        let fresh = || restored()?.recheck_for_discard(observed(4)?, observed(5)?);
        assert!(
            fresh()?
                .recheck_for_discard(observed(6)?, observed(7)?)
                .is_err()
        );
        let checked = fresh()?.discard(&d, Isolation::default())?;
        let checked_id = checked.review()["discard_id"].as_str().unwrap().to_string();
        let checked_intent = serde_json::to_vec_pretty(checked.review())?;
        assert_ne!(checked_id, discard_id);
        assert!(checked.authorize(&discard_id).is_err());
        let alternate = restored()?.recheck_for_discard(observed(4)?, observed(6)?)?;
        assert!(
            alternate
                .discard(&d, Isolation::default())?
                .authorize(&checked_id)
                .is_err()
        );
        let blank = read(11, 4, false, &rehearsal::blank(true)?.encode_to_vec())?;
        let verified = fresh()?
            .discard(&d, Isolation::default())?
            .authorize(&checked_id)?
            .verify(&observed(6)?, &blank)?;
        let verified = serde_json::to_vec_pretty(&verified)?;
        let (mut other, _, _) = raw(sink)?;
        other.bind_review(b"independent scene trial", b"events");
        assert!(
            restored()?
                .import(
                    &mut other,
                    &d,
                    &checked_intent,
                    &verified,
                    &observed(6)?,
                    &blank
                )
                .is_err()
        );
        fresh()?.import(
            &mut other,
            &d,
            &checked_intent,
            &verified,
            &observed(6)?,
            &blank,
        )?;
        assert_eq!(scope(&other, sink).unwrap()["permits_save"], false);
        assert!(
            restored()?
                .import(&mut loaded, &d, &intent, b"{}", &last, &returned)
                .is_err()
        );
        assert!(
            restored()?
                .import(&mut loaded, &d, b"{}", &receipt, &last, &returned)
                .is_err()
        );
        assert!(
            restored()?
                .import(&mut loaded, &d, &intent, &receipt, &last, &last)
                .is_err()
        );
        assert!(scope(&loaded, sink).is_none());
        restored()?.import(&mut loaded, &d, &intent, &receipt, &last, &returned)?;
        assert_eq!(
            scope(&loaded, sink).unwrap()["same_unit_sidechain_trial_loaded"],
            true
        );
        assert_eq!(scope(&loaded, sink).unwrap()["permits_save"], false);
        verified_edits(&loaded, &d, &before, &active, sink)?;
        let portable = Catalog::load(&loaded.encode()?)?;
        assert!(scope(&portable, sink).is_none());
        assert!(
            plan()?
                .verify(&record, &result, |i| observed(i.min(1)), observed(3)?)
                .is_err()
        );
        assert!(
            plan()?
                .verify(&record, &result, observed, read(8, 7, true, &active)?)
                .is_err()
        );
        assert!(
            plan()?
                .verify(b"{}", &result, observed, observed(3)?)
                .is_err()
        );
    }
    Ok(())
}

fn verified_edits(cat: &Catalog, d: &Draft, original: &[u8], active: &[u8], id: u32) -> Result<()> {
    let target = d.revise(cat, "R1C3", "sidechain", None, json!("R1C1"))?;
    let off = target.revise(cat, "R1C3", "sidechain", None, json!("Off"))?;
    let initial = initial(cat, d, original)?;
    let plan = initial.preview_cached(&target, cat)?;
    assert_eq!(plan["request_count"], 1);
    assert_eq!(plan["expected_working_sha256"], digest(active));
    assert!(plan["control_scope_sha256"].is_string());
    assert!(Start::validate_request(&target, cat).is_err());
    let mut binding = initial.bound;
    let next = binding.continuation(&target, cat, Purpose::Working)?;
    assert_ne!(binding.control_scope()?, next.control_scope()?);
    let actual = &initial.actual;
    let review = |b: &Binding, grid: &[u8]| Delta::new(actual, actual, actual, b, grid, Some(cat));
    assert_eq!(review(&next, active)?.review["request_count"], 0);
    let cleared = next.continuation(&off, cat, Purpose::Working)?;
    assert_eq!(review(&cleared, active)?.projected, original);
    assert_eq!(review(&cleared, original)?.review["request_count"], 0);
    assert!(next.saved_route(active).is_err());
    assert!(cleared.saved_route(original).is_err());
    binding.reopened = true;
    assert!(
        binding
            .continuation(&target, cat, Purpose::Working)
            .is_err()
    );
    let mut moved = target.clone();
    let sink = moved.doc.blocks.remove("R1C3").unwrap();
    moved.doc.blocks.insert("R1C4".into(), sink);
    assert!(Link::resolve(&moved).is_err());
    let mut changed = target.clone();
    changed.doc.blocks.get_mut("R1C1").unwrap().id = 16005;
    assert!(Link::resolve(&changed).is_err());
    let mut unrelated = original.to_vec();
    unrelated.extend([0xa0, 0x06, 1]);
    assert!(review(&next, &unrelated).is_err());
    for other in [16011, 16012, 18012, 30001]
        .into_iter()
        .filter(|&m| m != id)
    {
        assert!(cat.sidechain_grid(other).is_none());
    }
    Ok(())
}

#[test]
fn reject_changed_companions_menus_flags_unrelated_bytes_or_a_later_session() -> Result<()> {
    let (cat, d, p) = raw(16011)?;
    let before = p.encode_to_vec();
    let trial = |s: Session| s.sidechain_trial(&cat, Isolation::default());
    let mut later = initial(&cat, &d, &before)?;
    later.history.revision = 2;
    assert!(trial(later).is_err());
    for field in [
        "mono", "range", "menu", "flags", "shared", "dynamic", "partial", "active",
    ] {
        let mut g = Preset::decode(before.as_slice())?;
        let b = &mut g.chains[0].models[2];
        match field {
            "mono" => b.params[5].param_values[6] = ParamValue::from_float(1.0),
            "range" => b.params[5].expression_max = Some(0.9),
            "menu" => b.params[4].dynamic_metadata[14] = "R1 C2".into(),
            "flags" => b.sidechain_sink_flag = Some(true),
            "shared" => b.params[4].scene_mode = true,
            "dynamic" => {
                b.params[4].dynamic_steps.pop();
            }
            "partial" => {
                b.params.pop();
            }
            _ => enable(&mut g),
        };
        let bad = g.encode_to_vec();
        assert!(initial(&cat, &d, &bad).and_then(trial).is_err(), "{field}");
        assert!(
            trial(initial(&cat, &d, &before)?)?
                .preflight(&read(3, 7, true, &bad)?)
                .is_err()
        );
    }
    let plan = trial(initial(&cat, &d, &before)?)?;
    let id = plan.review()["build_id"].as_str().unwrap().to_owned();
    let mut permit = plan.authorize(&id, &read(3, 7, true, &before)?)?;
    permit.begin(read(4, 7, true, &before)?)?;
    let mut active = p;
    enable(&mut active);
    active.chains[0].models[2].params[5].param_values[0] = ParamValue::from_float(1.0);
    assert!(
        permit
            .accept(read(5, 7, true, &active.encode_to_vec())?)
            .is_err()
    );
    Ok(())
}

#[test]
fn unmeasured_declarations_and_near_matches_cannot_enter_a_trial() -> Result<()> {
    for (id, key, value) in [
        (16011, "TRIGGER", "SOURCE"),
        (16012, "Left,Mono,Right", "Mono,Left,Right"),
        (16011, "sidechain_in=\"5\"", "sidechain_in=\"3\""),
        (18012, "displayPos=\"51\"", "displayPos=\"50\""),
        (30001, "S/C SOURCE", "SOURCE"),
        (30001, "expAssignable=\"false\"", "expAssignable=\"true\""),
    ] {
        let contract = qualification::Contract::of(id).unwrap();
        let catalog = Catalog::from_target(&sidechain_trial_catalog(None))?;
        assert!(contract.link(id, &catalog).is_err());
        let (cat, _, _) = fixture_with(id, &sidechain_trial_catalog(Some((key, value))))?;
        assert!(contract.link(id, &cat).is_err(), "{id} {key}");
    }
    Ok(())
}
