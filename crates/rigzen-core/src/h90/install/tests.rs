use super::*;
use crate::h90::source::tests::program;

pub(super) fn programs() -> BTreeMap<u8, Definition> {
    BTreeMap::from([
        (1, Definition::read(&program(false, None)).unwrap()),
        (99, Definition::read(&program(true, Some(0))).unwrap()),
    ])
}

fn setup() -> (Playlist, Policy) {
    let mut s = Playlist::simulated().unwrap();
    s.manifest = Some(digest(b"synthetic archive"));
    let policy = Policy {
        allowed: BTreeSet::from([1, 99]),
        init_sha256: Some(digest(&s.entries[&1].raw)),
    };
    (s, policy)
}

#[test]
fn a_partial_offline_catalog_resolves_only_the_requested_effects() -> Result<()> {
    use crate::h90::source::tests::effects;
    let (mut state, policy) = setup();
    let blank = &state.entries[&1];
    state.catalog = Catalog::default();
    state.catalog.register(&blank.ids, blank.codes)?;
    let mut spring = Definition::read(&effects(false))?;
    spring.name = "Example single".into();
    let duo = Definition::read(&effects(true))?;
    let defs = BTreeMap::from([(1, spring), (99, duo)]);
    let reference = |code| BTreeMap::from([(code, synthetic(&format!("effect/{code}")))]);
    state
        .catalog
        .merge_references(&reference(catalog::SPRING))?;
    assert_eq!(
        state.catalog.requirements(&defs[&1])?,
        json!({"sides":["com.eventide.h9.spring","empty"],"available":true,"missing":[]})
    );
    assert_eq!(
        state.catalog.requirements(&defs[&99])?,
        json!({"sides":["com.eventide.h9.rotary","com.eventide.h9.spring"],"available":false,
            "missing":["com.eventide.h9.rotary"]})
    );
    let blocked = state.plan("test", &defs, &policy)?;
    assert_eq!(
        blocked.report()["blockers"],
        json!([{"slot":99,"reason":"missing_effect_reference"}])
    );
    state
        .catalog
        .merge_references(&reference(catalog::ROTARY))?;
    assert_eq!(
        state.catalog.requirements(&programs()[&1])?["available"],
        false
    );
    assert!(
        defs.values()
            .all(|d| state.catalog.requirements(d).unwrap()["available"] == true)
    );
    let plan = state.plan("test", &defs, &policy)?;
    let reviewed = plan.report()["plan_id"].as_str().unwrap();
    let stage = plan.stage(&state, reviewed)?;
    plan.verify_stage(&stage)?;
    for (slot, file) in stage.programs {
        assert!(Definition::read(&file)? == defs[&slot]);
    }
    Ok(())
}

#[test]
fn both_boundaries_round_trip_through_shared_init_and_new_saved_ids() {
    let original = programs();
    let out = rehearse("test", &original).unwrap();
    assert_eq!(out.report["unrelated_slots_unchanged"], 97);
    assert_eq!(out.report["transmitted"], false);
    for (&slot, d) in &original {
        let bytes = &out.programs[&slot];
        assert_ne!(bytes, &d.encode().unwrap());
        assert!(d == &Definition::read(bytes).unwrap());
    }
}

#[test]
fn independent_packet_checks_reject_redirects_damage_and_replay() {
    let mut state = Playlist::simulated().unwrap();
    let first = state.entries[&1].clone();
    let c = state
        .bind(1, &programs()[&1], true, &mut state.reserved())
        .unwrap();
    let report = state.audit_request(1, &c.entry.raw, &c.frame).unwrap();
    assert_eq!(report["device_delivery_verified"], false);
    assert!(state.audit_request(1, &first.raw, &c.frame).is_err());
    assert!(state.audit_request(99, &c.entry.raw, &c.frame).is_err());
    assert!(packet::decode(&c.frame, &state.list, 99).is_err());
    assert!(packet::decode(&c.frame, &synthetic("foreign"), 1).is_err());
    for i in [0, 4, 5, 7, 17, c.frame.len() - 1] {
        let mut damaged = c.frame.clone();
        damaged[i] ^= 1;
        assert!(packet::decode(&damaged, &state.list, 1).is_err());
    }
    receive(&mut state, 1, &c.frame, &first).unwrap();
    assert!(receive(&mut state, 1, &c.frame, &first).is_err());
    assert!(state.entries[&2] == first);
}

#[test]
fn requires_the_exact_init_and_rejects_protected_active_changed_or_unverified_targets() {
    let (s, mut p) = setup();
    let d = programs();
    let id = |s: &Playlist, p: &Policy| {
        s.plan("a", &d, p).unwrap().report()["plan_id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let approved = id(&s, &p);
    let blocked = |s: &Playlist, p: &Policy| {
        let plan = s.plan("a", &d, p).unwrap();
        assert_eq!(plan.review["can_stage"], false);
        assert!(plan.stage(s, &id(s, p)).is_err());
    };
    let plan = s.plan("a", &d, &p).unwrap();
    assert!(plan.stage(&s, "stale").is_err());
    let mut other = s.clone();
    other.manifest = Some(digest(b"later"));
    assert!(plan.stage(&other, &approved).is_err());
    other.working = Some(31);
    other.working_controls = Some(10);
    blocked(&other, &p);
    other.working = None;
    other.edit_marker = Some(1);
    blocked(&other, &p);
    other.edit_marker = None;
    other.entries.get_mut(&99).unwrap().blank = false;
    blocked(&other, &p);
    p.allowed.remove(&1);
    blocked(&s, &p);
    p.allowed.insert(1);
    p.init_sha256 = Some(digest(b"bad"));
    blocked(&s, &p);
}

#[test]
fn unresolved_working_data_blocks_a_creation_even_with_matching_knobs() -> Result<()> {
    let mut state = super::device::tests::guarded_target()?;
    let mut d = programs();
    d.remove(&99);
    let policy = Policy {
        allowed: BTreeSet::from([1]),
        init_sha256: Some(digest(&state.entries[&1].raw)),
    };
    let plan = state.plan("example", &d, &policy)?;
    assert_eq!(plan.report()["can_stage"], true);
    let id = plan.report()["plan_id"].as_str().unwrap().to_owned();
    let staged = plan.stage(&state, &id)?;
    assert!(plan.creation(staged).is_ok());
    state
        .working_performance
        .as_mut()
        .unwrap()
        .supported_fields_match = false;
    assert!(state.working_controls.is_some());
    let rejected = state.plan("example", &d, &policy)?;
    assert_eq!(
        rejected.report()["blockers"][0]["reason"],
        "working_performance_unverified"
    );
    assert!(rejected.stage(&state, &id).is_err());
    Ok(())
}

#[test]
fn text_only_drift_can_explain_an_existing_slot_but_cannot_confirm_a_new_import() -> Result<()> {
    let (s, mut policy) = setup();
    policy.allowed.remove(&99);
    let mut d = programs();
    d.remove(&99);
    let plan = s.plan("a", &d, &policy)?;
    let staged = plan.stage(&s, plan.review["plan_id"].as_str().unwrap())?;
    let mut after = s.clone();
    let (ids, _) = Ids::read(&staged.programs[&1])?;
    let mut variant = builder::with_lf(&d[&1], &ids)?;
    after
        .entries
        .insert(1, Entry::decode(variant.clone().into())?);
    let check = after.plan("a", &d, &policy)?;
    assert_eq!(check.review["already_satisfied"], true);
    assert_eq!(
        check.review["actions"]["1"]["native_encoding"]["status"],
        "algorithm_json_spelling_only"
    );
    assert_eq!(check.review["can_stage"], false);
    assert!(plan.compare_saved(&staged, &after).is_err());

    // An ignored suffix is still unrelated native data. A program with
    // matching settings and extra bytes must block, even for a no-op.
    variant.extend([0; 4]);
    after.entries.insert(1, Entry::decode(variant.into())?);
    assert!(after.entries[&1].matches(&d[&1]));
    let blocked = after.plan("a", &d, &policy)?;
    assert_eq!(blocked.review["actions"]["1"]["action"], "blocked");
    assert_eq!(
        blocked.review["blockers"][0]["reason"],
        "unexplained_native_differences"
    );
    assert_ne!(blocked.review["already_satisfied"], true);
    assert!(
        blocked
            .stage(&after, blocked.review["plan_id"].as_str().unwrap())
            .is_err()
    );
    assert!(plan.compare_saved(&staged, &after).is_err());
    Ok(())
}

#[test]
fn accept_only_exact_created_content_preserve_the_other_slots_and_detect_bad_bindings() {
    let (s, p) = setup();
    let d = programs();
    let plan = s.plan("a", &d, &p).unwrap();
    let mut stage = plan
        .stage(&s, plan.review["plan_id"].as_str().unwrap())
        .unwrap();
    plan.verify_stage(&stage).unwrap();
    let mut after = s.clone();
    for (slot, raw) in &stage.programs {
        let ids = s.catalog.bind(codes(&d[slot]), fresh_id).unwrap();
        let rebased = reidentify(raw, ids.identities()).unwrap();
        after
            .entries
            .insert(*slot, Entry::decode(rebased.into()).unwrap());
    }
    let good = plan.compare_saved(&stage, &after).unwrap();
    assert_eq!(good["other_slots_unchanged"], 97);
    assert_eq!(good["recall_verified"], false);
    let complete = after.plan("a", &d, &Policy::default()).unwrap();
    assert_eq!(complete.report()["already_satisfied"], true);
    assert_eq!(complete.report()["can_stage"], false);
    assert!(
        complete
            .stage(&after, complete.report()["plan_id"].as_str().unwrap())
            .is_err()
    );
    let mut recall = after.clone();
    recall.working = Some(99);
    assert!(plan.compare_recall(&after, &recall).is_err());
    recall.working_controls = Some(10);
    assert!(plan.compare_recall(&after, &recall).is_err());
    recall.working_performance =
        Some(builder::performance_example(&recall.entries[&99].raw, 99).unwrap());
    assert_eq!(plan.compare_recall(&after, &recall).unwrap()["slot"], 99);
    recall.edit_marker = Some(0);
    assert!(plan.compare_recall(&after, &recall).is_err());
    recall.edit_marker = None;
    recall.entries.insert(20, after.entries[&99].clone());
    assert!(plan.compare_recall(&after, &recall).is_err());
    assert!(after.plan("a", &d, &p).unwrap().create.is_empty());
    let mut bad = after.clone();
    bad.entries.insert(20, bad.entries[&99].clone());
    assert!(plan.compare_saved(&stage, &bad).is_err());
    let mut bad = after.clone();
    let first = bad.entries[&1].clone();
    let second = bad.entries[&99].clone();
    bad.entries.insert(
        99,
        Entry::decode(
            reidentify(&second.raw, first.ids.identities())
                .unwrap()
                .into(),
        )
        .unwrap(),
    );
    assert!(plan.compare_saved(&stage, &bad).is_err());
    let mut bad = after.clone();
    let mut modified = d[&99].clone();
    modified.routing = "series".to_owned();
    bad.entries.insert(
        99,
        Entry::decode(builder::build_with(&modified, &second.ids).unwrap().into()).unwrap(),
    );
    assert!(plan.compare_saved(&stage, &bad).is_err());
    stage.programs.insert(1, program(false, None));
    assert!(plan.verify_stage(&stage).is_err());
}
