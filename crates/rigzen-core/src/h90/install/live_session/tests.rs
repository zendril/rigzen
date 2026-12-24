use super::*;
#[path = "tests/additional.rs"]
mod additional;
#[path = "tests/assignments.rs"]
mod assignments;
#[path = "tests/rounded_time.rs"]
mod rounded_time;
#[path = "tests/sound.rs"]
mod sound;
use crate::h90::{
    builder::{
        self, Ids,
        factory_tests::{count, directory},
    },
    factory::Library,
    install::{Entry, device::tests::guarded_program},
    source::example_room,
    tone::NativeLibrary,
};

const SLOT: u8 = 42;
const MIX: [u32; 3] = [0, 6, 0];
const SIZE: [u32; 3] = [0, 6, 2];

fn reversal_digest(proof: RestoredLibrary) -> String {
    let ReturnEvidence::Reversal(id) = proof.evidence else {
        panic!("expected an exact reversal")
    };
    id
}

// Start with a real draft and a synthetic selection receipt. Rebuild the
// wire frames and the full inventory independently for each observation.
pub(super) struct Rig {
    pub(super) library: Library,
    draft: NativeDraft,
    selection: RecallObservation,
}

fn snapshot(p: &Playlist, marker: Option<u8>, values: &[([u32; 3], f32)]) -> Result<Vec<u8>> {
    builder::working_recall(
        &p.list,
        p.entries.values().map(|e| (&e.ids, e.name.as_str())),
        &p.entries[&SLOT].raw,
        SLOT,
        marker,
        values,
        |_| {},
    )
}

fn capture(p: &Playlist, raw: &[u8]) -> Result<WorkingObservation> {
    Ok(WorkingObservation::test_capture(p, raw.to_vec())?.0)
}

impl Rig {
    pub(super) fn new() -> Result<Self> {
        let mut before = guarded_program(&example_room(false, None))?;
        let profile = before.device_profile()?;
        let example = &before.entries[&99];
        let lib = Library::replay(
            profile,
            1,
            count(1),
            directory(&[(&example.ids, &example.name)]),
            [(1, example.raw.to_vec())].into(),
        )?;
        let source = br#"{"format":"rigzen.h90.draft","version":1,
            "name":"Session trial","routing":"series",
            "a":{"algorithm":"Room","reference":1,"controls":{"Mix":16,"Size":40}}}"#;
        let draft = NativeLibrary::new(&lib)?.compile(source, None)?;
        let ids = Ids {
            references: example.ids.references.clone(),
            scope: example.ids.scope.clone(),
            ..builder::offline_ids("synthetic session")
        };
        let bytes = draft.build_with(profile, &ids)?;
        let saved = Entry::decode_target(bytes.into(), profile)?;
        before.entries.insert(SLOT, saved);
        let clean = capture(&before, &snapshot(&before, None, &[])?)?;
        let mut after = clean.inventory;
        // test_capture attaches the profile after decoding. Restore the
        // profile-specific comparison used in the library receipt.
        after.library_working = Some(comparison::performance::library(
            &parse_native(&before.entries[&SLOT].raw)?,
            &clean.working,
            ["Room", "Thru"],
        )?);
        let intent = serde_json::to_vec_pretty(draft.library_selection(&before, SLOT)?.preview())?;
        Ok(Self {
            library: lib,
            draft,
            selection: RecallObservation {
                before,
                after,
                intent,
            },
        })
    }

    pub(super) fn read(&self, raw: &[u8]) -> Result<WorkingObservation> {
        capture(&self.selection.before, raw)
    }

    fn clean(&self) -> Result<WorkingObservation> {
        self.read(&snapshot(&self.selection.before, None, &[])?)
    }

    pub(super) fn session(&self) -> Result<LiveSession> {
        self.draft.live_session(&self.selection, self.clean()?)
    }

    pub(super) fn marked(&self, values: &[([u32; 3], f32)]) -> Result<Vec<u8>> {
        snapshot(&self.selection.before, Some(1), values)
    }

    pub(super) fn events(&self, at: [u32; 3], amount: u8) -> Vec<u8> {
        let key = if at == MIX { "mmix" } else { "size" };
        let id = &self.selection.before.entries[&SLOT].ids.program;
        builder::knob_events(id, SLOT, at, key, amount)
    }
}

fn change(control: &str, value: f64) -> LiveChange {
    LiveChange {
        side: 'A',
        control: control.into(),
        value,
    }
}

fn request(n: f64) -> LiveRequest {
    LiveRequest::Change {
        changes: vec![change("Mix", n)],
    }
}

#[test]
fn sound_key_uses_fresh_program_and_preserves_manual_knobs() -> Result<()> {
    use crate::source::Adjustment;
    let rig = Rig::new()?;
    let mut session = rig.session()?;
    let source = rig.draft.portable()?;
    let edit = |at: &str, control: &str, value: Value| Adjustment {
        at: at.into(),
        control: control.into(),
        value,
        scene: None,
    };
    let mix = |n| edit("A", "Mix", json!(n));
    let target = source.revised(&[mix(21)])?;
    let plan = |s: &LiveSession, desired: &crate::h90::tone::PortableProgram| -> Result<_> {
        let (request, pending) = s.sound_request(&rig.library, desired)?;
        Ok((s.plan(&request)?, pending))
    };
    assert!(plan(&session, &source)?.0.is_empty());
    let other = source.revised(&[edit("layout", "routing", json!("parallel"))])?;
    assert!(plan(&session, &other).is_err());
    let hand = rig.marked(&[(SIZE, 32.)])?;
    session.refresh(rig.read(&hand)?)?;
    let conflicting = target.revised(&[edit("A", "Size", json!(31))])?;
    assert!(plan(&session, &conflicting).is_err());
    let (mut change, pending) = plan(&session, &target)?;
    assert_eq!(pending[0]["control"], "Size");
    assert_eq!(change.len(), 1);
    let stale = change.review()["edit_id"].as_str().unwrap().to_owned();
    assert!(change.authorize(&session, &stale, &rig.clean()?).is_err());
    let (mut change, _) = plan(&session, &target)?;
    change.authorize(&session, &stale, &rig.read(&hand)?)?;
    let _ = change.next_write()?;
    let both = rig.marked(&[(SIZE, 32.), (MIX, 21.)])?;
    change.observe(&rig.events(MIX, 21), &both, None)?;
    let receipt = change.finish(&mut session, rig.read(&both)?)?;
    assert_eq!(receipt["verification"]["saved_programs_unchanged"], 99);
    let (repeat, pending) = plan(&session, &target)?;
    assert!(repeat.is_empty());
    assert_eq!(pending[0]["working"], 32.);
    let accepted = target.revised(&[edit("A", "Size", json!(32))])?;
    let (repeat, pending) = plan(&session, &accepted)?;
    assert!(repeat.is_empty());
    assert_eq!(pending, json!([]));
    Ok(())
}

#[test]
fn portable_acceptance_requires_a_matching_review_and_unchanged_refresh() -> Result<()> {
    let rig = Rig::new()?;
    let mut session = rig.session()?;
    let tone = |s: &LiveSession| -> Result<LiveTone> {
        LiveTone::parse(s.tone()?["yaml"].as_str().unwrap().as_bytes())
    };
    let clean = tone(&session)?;
    let hand = rig.marked(&[(MIX, 21.)])?;
    session.refresh(rig.read(&hand)?)?;
    let current = tone(&session)?;
    assert!(session.resolve_program(&rig.library, &clean, None).is_err());
    let review = session.resolve_program(&rig.library, &current, None)?;
    let accept = review["review_id"].as_str();
    assert!(accept.is_some() && review.get("yaml").is_none());
    assert_eq!(review["manual_controls"][0]["control"], "Mix");
    assert!(
        session
            .resolve_program(&rig.library, &current, accept)
            .is_err()
    );
    session.refresh(rig.read(&hand)?)?;
    assert!(
        session
            .resolve_program(&rig.library, &current, Some("other"))
            .is_err()
    );
    let accepted = session.resolve_program(&rig.library, &current, accept)?;
    assert_eq!(accepted["matching_revision_writes"], 0);
    assert_eq!(accepted["definition"]["a"]["controls"]["mmix"], 21.);
    assert_eq!(
        accepted["accepted_manual_controls"],
        review["manual_controls"]
    );
    assert!(
        session
            .prepare_save(&current, &rig.library, "No save", 43, None)
            .is_err()
    );
    assert!(session.plan(&request(25.)).is_err());
    let yaml = accepted["yaml"].as_str().unwrap();
    assert!(!yaml.contains("reference") && !yaml.contains("selection_id"));
    assert_eq!(
        crate::sound::rehearse_h90(yaml.as_bytes(), "replacement")?["repeat"]["creates"],
        0
    );
    session.refresh(rig.read(&rig.marked(&[(MIX, 22.)])?)?)?;
    assert!(
        session
            .resolve_program(&rig.library, &current, accept)
            .is_err()
    );
    assert!(
        session
            .resolve_program(&rig.library, &tone(&session)?, accept)
            .is_err()
    );
    Ok(())
}

#[test]
fn portable_review_combines_a_working_revision_with_an_unrelated_hand_edit() -> Result<()> {
    let rig = Rig::new()?;
    let mut session = rig.session()?;
    let mut edit = session.plan(&request(23.))?;
    let first = rig.marked(&[(MIX, 23.)])?;
    edit.observe(&rig.events(MIX, 23), &first, None)?;
    edit.finish(&mut session, rig.read(&first)?)?;
    let after = rig.marked(&[(MIX, 23.), (SIZE, 32.)])?;
    session.refresh(rig.read(&after)?)?;
    let tone = LiveTone::parse(session.tone()?["yaml"].as_str().unwrap().as_bytes())?;
    let review = session.resolve_program(&rig.library, &tone, None)?;
    assert_eq!(review["manual_controls"].as_array().unwrap().len(), 1);
    assert_eq!(review["manual_controls"][0]["control"], "Size");
    assert_eq!(review["changes"].as_array().unwrap().len(), 2);
    let accept = review["review_id"].as_str();
    session.refresh(rig.read(&after)?)?;
    let result = session.resolve_program(&rig.library, &tone, accept)?;
    assert_eq!(result["definition"]["a"]["controls"]["mmix"], 23.);
    assert_eq!(result["definition"]["a"]["controls"]["size"], 32.);
    assert_eq!(result["assignments"], json!([2, 0]));
    session.refresh(rig.read(&after)?)?;
    assert!(
        session
            .resolve_program(&rig.library, &tone, accept)
            .is_err()
    );
    Ok(())
}

fn exercise() -> LiveRequest {
    LiveRequest::Exercise {
        changes: vec![change("Mix", 21.)],
    }
}

fn id(plan: &LiveRevision) -> String {
    plan.review()["edit_id"].as_str().unwrap().into()
}

// The synthetic Room fixture has a deliberately arbitrary taper. Move Size
// out of ordinary discovery to test measurement without teaching the editor
// a formula or changing the public Room profile.
fn trial_session(rig: &Rig) -> Result<LiveSession> {
    let mut session = rig.session()?;
    let index = session
        .targets
        .iter()
        .position(|t| t.address == SIZE)
        .unwrap();
    let mut target = session.targets.remove(index);
    target.mode = "measured_position".into();
    target.draft_control = None;
    target.step = None;
    session
        .read_only
        .push(json!({"address":SIZE,"control":"Size"}));
    session.trials.push(live_targets::Trial {
        target,
        standalone: false,
        replay_only: false,
        position: 0.25,
    });
    Ok(session)
}

#[test]
fn a_withdrawn_position_can_only_replay_its_original_journal() -> Result<()> {
    let rig = Rig::new()?;
    let mut session = trial_session(&rig)?;
    let request = session.position_exercise(None)?;
    let bytes = serde_json::to_vec_pretty(session.plan(&request)?.review())?;
    session.trials[0].replay_only = true;
    assert!(session.position_exercise(None).is_err());
    assert!(session.plan(&request).is_err());
    let mut replay = session.replay_plan(&request, &bytes)?;
    assert!(
        replay
            .authorize(&session, &id(&replay), &rig.clean()?)
            .is_err()
    );
    assert!(replay.next_write().is_err());
    Ok(())
}

#[test]
fn explicit_positions_are_never_included_in_an_automatic_batch() -> Result<()> {
    let rig = Rig::new()?;
    let mut session = trial_session(&rig)?;
    session.trials[0].standalone = true;
    assert!(session.position_exercise(None).is_err());
    let single = session.position_exercise(Some(vec![change("Size", 0.25)]))?;
    assert_eq!(session.plan(&single)?.review()["edit_count"], 2);
    let batch = session.position_exercise(Some(vec![change("Size", 0.25), change("Mix", 0.75)]))?;
    assert!(session.plan(&batch).is_err());
    let arbitrary = session.position_exercise(Some(vec![change("Size", 0.26)]))?;
    assert!(session.plan(&arbitrary).is_err());
    Ok(())
}

#[test]
fn position_trials_require_the_whole_receipt_and_replay_only_the_measured_point() -> Result<()> {
    let rig = Rig::new()?;
    let mut session = trial_session(&rig)?;
    let request = session.position_exercise(None)?;
    let setting = |n| LiveRequest::Change {
        changes: vec![change("Size", n)],
    };
    assert!(session.plan(&setting(32.)).is_err());
    let mut plan = session.plan(&request)?;
    assert_eq!(plan.len(), 2);
    let bytes = serde_json::to_vec_pretty(plan.review())?;
    let mut replay = session.replay_plan(&request, &bytes)?;
    assert!(
        replay
            .authorize(&session, &id(&plan), &rig.clean()?)
            .is_err()
    );
    assert_eq!(plan.review()["steps"][0]["unit"], "position");
    assert_eq!(plan.review()["steps"][0]["to"], 0.25);
    assert_eq!(plan.review()["steps"][1]["to"], 40. / 128.);
    let point = rig.marked(&[(SIZE, 32.)])?;
    let back = rig.marked(&[])?;
    let forward = rig.events(SIZE, 32);
    let reverse = rig.events(SIZE, 40);
    plan.authorize(&session, &id(&plan), &rig.clean()?)?;
    plan.next_write()?;
    assert!(plan.next_write().is_err());
    plan.observe(&forward, &point, Some(&point))?;
    assert!(session.plan(&setting(32.)).is_err());
    plan.next_write()?;
    plan.observe(&reverse, &back, None)?;
    let receipt = plan.finish(&mut session, rig.read(&back)?)?;
    assert_eq!(receipt["verification"]["steps"][0]["display"], "32");
    assert_eq!(receipt["verification"]["zero_write_repeats"], 1);
    assert_eq!(receipt["verification"]["working_restored"], true);
    let mut replayed = trial_session(&rig)?;
    replay.observe(&forward, &point, Some(&point))?;
    replay.observe(&reverse, &back, None)?;
    assert_eq!(replay.finish(&mut replayed, rig.read(&back)?)?, receipt);
    assert_eq!(replayed.controls()?, session.controls()?);
    assert!(session.position_exercise(None).is_err());
    let report = session.controls()?;
    let item = report["controls"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["address"] == json!(SIZE))
        .unwrap();
    assert_eq!(item["allowed_values"], json!([40., 32.]));
    assert_eq!(item["measured_points"][1]["position"], 0.25);
    assert!(item.get("display_choices").is_none());
    assert!(
        session
            .display_value('A', item["control"].as_str().unwrap(), "32")
            .is_err()
    );
    session.restore_only = true;
    assert!(
        session
            .display_value('A', item["control"].as_str().unwrap(), "32")
            .unwrap_err()
            .to_string()
            .contains("restore the interrupted")
    );
    session.restore_only = false;
    for bad in [0.25, 31., 32.00000001, 39., 41.] {
        assert!(session.plan(&setting(bad)).is_err());
    }
    let mut edit = session.plan(&setting(32.))?;
    let preview = edit.preview_with_saving(&session, &rig.library)?;
    assert_eq!(preview["save_projection"]["status"], "working_only");
    assert_eq!(preview["steps"][0]["mode"], "position");
    assert_eq!(preview["steps"][0]["to"], 32.);
    assert_eq!(preview["steps"][0]["position"], 0.25);
    edit.observe(&forward, &point, None)?;
    edit.finish(&mut session, rig.read(&point)?)?;
    assert!(session.plan(&setting(32.))?.is_empty());
    let tone = session.tone()?;
    let parsed = LiveTone::parse(tone["yaml"].as_str().unwrap().as_bytes())?;
    assert!(session.plan(&session.tone_request(&parsed)?)?.is_empty());
    assert_eq!(rig.session()?.selection, session.selection);
    assert!(trial_session(&rig)?.tone_request(&parsed).is_err());
    let mut restore = session.plan(&LiveRequest::Restore {})?;
    restore.observe(&reverse, &back, None)?;
    restore.finish(&mut session, rig.read(&back)?)?;
    session.restored()?;
    assert!(session.inventory_pair().is_ok());
    Ok(())
}

#[test]
fn position_trials_reject_misaddressed_requests_and_unconfirmed_readbacks() -> Result<()> {
    let rig = Rig::new()?;
    let session = trial_session(&rig)?;
    for changes in [
        vec![],
        vec![change("Size", 0.25), change("Size", 0.25)],
        vec![change("Mix", 0.25)],
        vec![change("Size", 0.250000001)],
        vec![change("Size", 32.)],
    ] {
        assert!(
            session
                .plan(&LiveRequest::ExercisePositions { changes })
                .is_err()
        );
    }
    let request = session.position_exercise(None)?;
    let a = rig.marked(&[(SIZE, 32.)])?;
    let b = rig.marked(&[(SIZE, 31.)])?;
    let both = rig.marked(&[(SIZE, 32.), (MIX, 21.)])?;
    for (events, first, again) in [
        (rig.events(SIZE, 31), &b, Some(&b)),
        (rig.events(MIX, 32), &a, Some(&a)),
        (rig.events(SIZE, 31), &a, Some(&a)),
        (rig.events(SIZE, 32), &a, None),
        (rig.events(SIZE, 32), &a, Some(&b)),
        (rig.events(SIZE, 32), &both, Some(&both)),
    ] {
        let mut plan = session.plan(&request)?;
        assert!(
            plan.observe(&events, first, again.map(Vec::as_slice))
                .is_err()
        );
        assert!(plan.next_write().is_err());
        assert!(plan.observe(&rig.events(SIZE, 32), &a, Some(&a)).is_err());
    }
    Ok(())
}

#[test]
fn interrupted_position_with_a_repeat_requires_both_exact_observations() -> Result<()> {
    let rig = Rig::new()?;
    let mut session = trial_session(&rig)?;
    let request = session.position_exercise(None)?;
    let events = rig.events(SIZE, 32);
    let point = rig.marked(&[(SIZE, 32.)])?;
    let other = rig.marked(&[])?;
    let plan = session.plan(&request)?;
    let initial = serde_json::to_vec_pretty(plan.review())?;
    let observe = |mut p: LiveRevision| -> Result<LiveRevision> {
        p.observe(&events, &point, Some(&point))?;
        Ok(p)
    };
    assert!(
        observe(plan)?
            .rechecked_position_probe(&mut session, rig.read(&point)?, rig.read(&point)?)
            .is_err()
    );
    for (first, second) in [(&point, &other), (&other, &point), (&other, &other)] {
        let replay = observe(session.replay_plan(&request, &initial)?)?;
        assert!(
            replay
                .rechecked_position_probe(&mut session, rig.read(first)?, rig.read(second)?)
                .is_err()
        );
    }
    let replay = observe(session.replay_plan(&request, &initial)?)?;
    let result =
        replay.rechecked_position_probe(&mut session, rig.read(&point)?, rig.read(&point)?)?;
    assert_eq!(result["rechecked_position_probe"]["step"], 1);
    assert!(session.restore_only && session.pending_position.is_some());
    assert!(session.plan(&request).is_err());
    assert_eq!(session.plan(&LiveRequest::Restore {})?.len(), 1);
    Ok(())
}

#[test]
fn a_rechecked_position_restore_needs_original_evidence_and_confers_no_edit() -> Result<()> {
    let rig = Rig::new()?;
    let mut session = trial_session(&rig)?;
    let request = session.position_exercise(None)?;
    let point = rig.marked(&[(SIZE, 32.)])?;
    let back = rig.marked(&[])?;
    let forward = rig.events(SIZE, 32);
    let reverse = rig.events(SIZE, 40);
    let initial = serde_json::to_vec_pretty(session.plan(&request)?.review())?;
    for (first, snapshot, other) in [(&point, &back, &point), (&point, &point, &back)] {
        let plan = session.replay_plan(&request, &initial)?;
        assert!(
            plan.rechecked_probe(
                &mut session,
                &forward,
                rig.read(first)?,
                snapshot,
                rig.read(other)?,
                other
            )
            .is_err()
        );
    }
    let plan = session.replay_plan(&request, &initial)?;
    let receipt = plan.rechecked_probe(
        &mut session,
        &forward,
        rig.read(&point)?,
        &point,
        rig.read(&point)?,
        &point,
    )?;
    assert_eq!(receipt["rechecked_probe"]["restoration_required"], true);
    let request = LiveRequest::Restore {};
    let review = serde_json::to_vec_pretty(session.plan(&request)?.review())?;
    let fresh = session.plan(&request)?;
    assert!(
        fresh
            .rechecked_position_restore(&mut session, rig.read(&back)?, rig.read(&back)?)
            .is_err()
    );
    for (first, other) in [(&point, &point), (&point, &back), (&back, &point)] {
        let mut check = session.replay_plan(&request, &review)?;
        check.observe(&reverse, &back, None)?;
        assert!(
            check
                .rechecked_position_restore(&mut session, rig.read(first)?, rig.read(other)?)
                .is_err()
        );
        assert!(session.restore_only && session.pending_position.is_some());
    }
    let mut bad = session.replay_plan(&request, &review)?;
    assert!(bad.observe(&forward, &back, None).is_err());
    let mut restored = session.replay_plan(&request, &review)?;
    restored.observe(&reverse, &back, None)?;
    let receipt =
        restored.rechecked_position_restore(&mut session, rig.read(&back)?, rig.read(&back)?)?;
    assert_eq!(receipt["verification"]["working_restored"], true);
    assert!(receipt["rechecked_position_restore"].is_object());
    assert!(!session.restore_only && session.pending_position.is_none());
    assert!(session.targets.iter().all(|t| t.address != SIZE));
    session.restored()?;
    Ok(())
}

#[test]
fn interrupted_position_trial_only_permits_the_outstanding_reversal() -> Result<()> {
    let rig = Rig::new()?;
    let mut session = trial_session(&rig)?;
    let request = session.position_exercise(None)?;
    let mut plan = session.plan(&request)?;
    let point = rig.marked(&[(SIZE, 32.)])?;
    plan.observe(&rig.events(SIZE, 32), &point, Some(&point))?;
    plan.interrupted(&mut session, rig.read(&point)?)?;
    assert!(session.plan(&request).is_err());
    assert!(session.tone().is_err());
    let mut restore = session.plan(&LiveRequest::Restore {})?;
    assert_eq!(restore.len(), 1);
    let back = rig.marked(&[])?;
    restore.observe(&rig.events(SIZE, 40), &back, None)?;
    restore.finish(&mut session, rig.read(&back)?)?;
    assert!(session.pending_position.is_none());
    assert!(
        session
            .plan(&LiveRequest::Change {
                changes: vec![change("Size", 32.)]
            })
            .is_err()
    );
    session.restored()?;
    Ok(())
}

#[test]
fn snapped_position_requires_an_independent_review_and_cannot_be_promoted() -> Result<()> {
    let rig = Rig::new()?;
    let mut session = trial_session(&rig)?;
    let request = session.position_exercise(None)?;
    let mut live = session.plan(&request)?;
    let bytes = serde_json::to_vec_pretty(live.review())?;
    let point = rig.marked(&[(SIZE, 31.)])?;
    let events = rig.events(SIZE, 31);
    live.authorize(&session, &id(&live), &rig.clean()?)?;
    live.next_write()?;
    assert!(live.observe(&events, &point, Some(&point)).is_err());
    assert!(live.next_write().is_err());
    let mut check = session.replay_plan(&request, &bytes)?;
    check.observe(&events, &point, Some(&point))?;
    let result = check.interrupted(&mut session, rig.read(&point)?)?;
    assert_eq!(result["verification"]["zero_write_repeats"], 0);
    assert_eq!(result["verification"]["steps"][0]["verified"], false);
    assert_eq!(
        result["probe_difference"]["requested_value_verified"],
        false
    );
    let mut restore = session.plan(&LiveRequest::Restore {})?;
    assert_eq!(restore.review()["steps"][0]["from"], 31.);
    let back = rig.marked(&[])?;
    restore.observe(&rig.events(SIZE, 40), &back, None)?;
    restore.finish(&mut session, rig.read(&back)?)?;
    assert!(session.targets.iter().all(|t| t.address != SIZE));
    Ok(())
}

#[test]
fn excess_mix_endpoint_is_visible_only_for_restoration() -> Result<()> {
    let rig = Rig::new()?;
    let mut session = rig.session()?;
    session.current = rig.read(&rig.marked(&[(MIX, 100_f32.next_up())])?)?;
    assert!(session.controls().is_err());
    session.restore_only = true;
    session.chain = "interrupted".to_owned();
    let report = session.controls_with_saving(&rig.library)?;
    assert_eq!(report["restoration_required"], true);
    assert_eq!(report["save_projection"]["status"], "restoration_required");
    assert!(report["save_coverage"]["test_revision"].is_null());
    assert!(session.plan(&request(21.)).is_err());
    assert!(session.tone().is_err());
    assert_eq!(session.plan(&LiveRequest::Restore {})?.len(), 1);
    Ok(())
}

#[test]
fn clean_recall_and_zero_write_requests() -> Result<()> {
    let mut rig = Rig::new()?;
    let mut session = rig.session()?;
    let report = session.controls()?;
    assert_eq!(report["slot"], SLOT);
    assert_eq!(report["selection_id"], report["revision_id"]);
    assert_eq!(report["device_writes"], 0);
    assert_eq!(report["hardware_verified"], false);
    assert_eq!(
        report["knobs"]["editable"].as_u64().unwrap()
            + report["knobs"]["read_only"].as_u64().unwrap(),
        10
    );
    assert!(
        report["read_only_controls"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["reason"] == "assigned"
                && r["editable"] == false
                && r["assignment_count"] == 1)
    );
    assert!(session.restored().is_err());
    let mut plan = session.plan(&request(16.))?;
    assert!(plan.is_empty());
    assert_eq!(plan.review()["edit_count"], 0);
    assert_eq!(plan.review()["saves"], 0);
    assert!(session.plan(&LiveRequest::Restore {})?.is_empty());
    let fresh = rig.clean()?;
    plan.authorize(&session, &id(&plan), &fresh)?;
    assert!(plan.next_write().is_err());
    let done = plan.finish(&mut session, fresh)?;
    assert_eq!(done["verification"]["steps"], json!([]));
    assert_eq!(done["verification"]["saved_programs_unchanged"], 99);
    assert!(
        rig.draft
            .live_session(&rig.selection, rig.read(&rig.marked(&[])?)?)
            .is_err()
    );
    rig.selection.intent.push(b' ');
    assert!(rig.session().is_err());
    Ok(())
}

#[test]
fn rejects_invalid_duplicate_and_unavailable_changes_before_any_write() -> Result<()> {
    let session = Rig::new()?.session()?;
    let requested = LiveRequest::parse(
        br#"{"operation":"change","changes":[{"side":"A","control":"Mix","value":21}]}"#,
    )?;
    assert_eq!(session.plan(&requested)?.len(), 1);
    assert!(LiveRequest::parse(br#"{"operation":"restore","changes":[]}"#).is_err());
    assert!(LiveRequest::parse(
        br#"{"operation":"change","changes":[{"side":"A","control":"Mix","value":21,"raw":1}]}"#,
    ).is_err());
    // An off-grid request must not round into a no-op at the initial Mix.
    for n in [f64::NAN, f64::INFINITY, 1e-90, -1., 12.5, 16.00000001, 101.] {
        assert!(session.plan(&request(n)).is_err());
    }
    for changes in [
        vec![],
        vec![change("Mix", 16.), change("Mix", 21.)],
        vec![change("Mix", 21.), change("Mix", 22.)],
        vec![change("Mix", 21.), change("Unavailable", 30.)],
        vec![LiveChange {
            side: 'B',
            ..change("Mix", 21.)
        }],
        vec![change("Mix", 21.); 65],
    ] {
        assert!(session.plan(&LiveRequest::Change { changes }).is_err());
    }
    assert!(
        session
            .plan(&LiveRequest::Exercise {
                changes: vec![change("Mix", 16.)]
            })
            .is_err()
    );
    let partial = session.plan(&LiveRequest::Change {
        changes: vec![change("Mix", 16.), change("Size", 32.)],
    })?;
    assert_eq!(partial.len(), 1);
    assert_eq!(partial.review()["steps"][0]["control"], "Size");
    Ok(())
}

#[test]
fn multi_control_change_and_restore_bind_each_write_to_verified_state() -> Result<()> {
    let rig = Rig::new()?;
    let mut session = rig.session()?;
    let change_both = LiveRequest::Change {
        changes: vec![change("Mix", 21.), change("Size", 32.)],
    };
    let mut plan = session.plan(&change_both)?;
    let mut stale = session.plan(&change_both)?;
    let key = id(&plan);
    let fresh = rig.clean()?;
    assert_eq!(plan.len(), 2);
    assert_eq!(key, id(&stale));
    assert!(!plan.needs_repeat());
    assert!(plan.next_write().is_err());
    assert!(plan.authorize(&session, "different", &fresh).is_err());
    let first = rig.marked(&[(MIX, 21.)])?;
    assert!(plan.authorize(&session, &key, &rig.read(&first)?).is_err());
    let mut collateral = rig.clean()?;
    collateral
        .inventory
        .entries
        .insert(2, collateral.inventory.entries[&99].clone());
    assert!(plan.authorize(&session, &key, &collateral).is_err());
    plan.authorize(&session, &key, &fresh)?;
    assert!(plan.authorize(&session, &key, &fresh).is_err());
    let both = rig.marked(&[(MIX, 21.), (SIZE, 32.)])?;
    for (i, (address, value, raw)) in [(MIX, 21, &first), (SIZE, 32, &both)]
        .into_iter()
        .enumerate()
    {
        let frame = plan.next_write()?.into_bytes();
        let (_, body) = sysex::wire::decode(&frame, &mut 512)?;
        assert_eq!(plan.review()["steps"][i]["property_sha256"], digest(&body));
        assert!(plan.next_write().is_err());
        plan.observe(&rig.events(address, value), raw, None)?;
    }
    assert!(plan.next_write().is_err());
    let done = plan.finish(&mut session, rig.read(&both)?)?;
    assert_eq!(done["verification"]["working_restored"], false);
    let controls = session.controls()?;
    let mix = controls["controls"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["control"] == "Mix")
        .unwrap();
    assert_eq!(mix["original"], 16.);
    assert_eq!(mix["current"], 21.);
    assert_eq!(controls["revision_id"], done["result_id"]);
    assert!(session.plan(&change_both)?.is_empty());
    // The same off-grid number cannot round into a baseline reversal either.
    assert!(session.plan(&request(16.00000001)).is_err());
    assert!(session.plan(&exercise()).is_err());
    assert!(session.restored().is_err());
    let mut restore = session.plan(&LiveRequest::Restore {})?;
    assert_eq!(restore.len(), 2);
    let steps = restore.review()["steps"].as_array().unwrap();
    assert!(steps.iter().all(|s| s["reverse"] == true));
    assert_eq!(steps[0]["control"], "Mix");
    assert_eq!(steps[0]["mode"], "display");
    assert_eq!(steps[0]["to"], 16.);
    assert_eq!(steps[1]["control"], "Size");
    assert_eq!(steps[1]["mode"], "position");
    // Older restores and explicit baseline revisions used position on Mix.
    for request in [LiveRequest::Restore {}, request(16.)] {
        let hint = json!({"steps":[{"mode":"position"}]});
        let earlier = session.build(&request, Some(&hint))?;
        assert_eq!(earlier.review()["steps"][0]["mode"], "position");
        let mut bytes = serde_json::to_vec_pretty(earlier.review())?;
        let mut replay = session.replay_plan(&request, &bytes)?;
        assert!(
            replay
                .authorize(&session, &id(&earlier), &rig.read(&both)?)
                .is_err()
        );
        assert!(replay.next_write().is_err());
        bytes.push(b' ');
        assert!(session.replay_plan(&request, &bytes).is_err());
    }
    restore.authorize(&session, &id(&restore), &rig.read(&both)?)?;
    let marked = rig.marked(&[])?;
    for (address, value, raw) in [
        (MIX, 16, rig.marked(&[(SIZE, 32.)])?),
        (SIZE, 40, marked.clone()),
    ] {
        restore.next_write()?;
        restore.observe(&rig.events(address, value), &raw, None)?;
    }
    let done = restore.finish(&mut session, rig.read(&marked)?)?;
    let proof = session.restored()?;
    assert_eq!(done["verification"]["working_restored"], true);
    assert!(matches!(&proof.evidence, ReturnEvidence::Reversal(id) if done["result_id"] == *id));
    rig.draft
        .library_restored_return(&rig.selection.before, &rig.selection, 99, &proof)?;
    // Even after the return the original review chain has expired.
    assert!(stale.authorize(&session, &key, &fresh).is_err());
    Ok(())
}

#[test]
fn automatic_exercise_includes_each_independent_effect_knob_once() -> Result<()> {
    let mut session = Rig::new()?.session()?;
    let mut gain = session.targets[0].clone();
    gain.address = [0, 4, 0];
    gain.control = "input_gain_db".into();
    session.targets.push(gain);
    let request = session.knob_exercise()?;
    let plan = session.plan(&request)?;
    let expected: Vec<_> = session
        .targets
        .iter()
        .filter(|t| t.address[1] == 6)
        .collect();
    let steps = plan.review()["steps"].as_array().unwrap();
    assert_eq!(steps.len(), expected.len() * 2);
    assert!(!steps.is_empty());
    for (pair, target) in steps.as_chunks::<2>().0.iter().zip(expected) {
        assert_eq!(pair[0]["control"], target.control);
        assert_eq!(pair[0]["repeat_check"], true);
        assert_eq!(pair[1]["reverse"], true);
        assert_eq!(pair[1]["to"], pair[0]["from"]);
    }
    session.targets.retain(|t| t.address[1] != 6);
    assert!(session.knob_exercise().is_err());
    Ok(())
}

#[test]
fn display_restores_an_exact_bipolar_scalar_without_position_rounding() -> Result<()> {
    let mut session = Rig::new()?.session()?;
    let target = session
        .targets
        .iter_mut()
        .find(|t| t.address == MIX)
        .unwrap();
    target.algorithm = "Hall".into();
    target.control = "Low Level".into();
    target.min = -100.;
    target.max = 100.;
    target.position = Some(0.59);
    target.current = 18.;
    assert!(wire_live::position_residue(target.position, 18.).is_some());
    let mut steps = Vec::new();
    let mut summary = Vec::new();
    push(
        &mut steps,
        &mut summary,
        target,
        17.,
        18.,
        Movement::Restore,
    )?;
    push(
        &mut steps,
        &mut summary,
        target,
        17.,
        18.,
        Movement::RecordedPosition,
    )?;
    assert_eq!(summary[0]["mode"], "display");
    assert_eq!(summary[1]["mode"], "position");
    assert_ne!(summary[0]["property_sha256"], summary[1]["property_sha256"]);
    assert_eq!(wire_live::position_residue(Some(0.5), 0.), None);
    assert_eq!(wire_live::position_residue(Some(0.59), 18.2), None);
    assert_eq!(wire_live::position_residue(Some(0.6), 18.), None);
    // Use an arbitrary bipolar knob near zero. One rounding in the scaling
    // calculation loses many scalar ULPs without changing the position.
    let position = 0.50125_f32;
    let original = position * 200.0 - 100.0;
    let result = (f64::from(position) * 200.0 - 100.0) as f32;
    assert_ne!(original, result);
    assert_eq!(
        wire_live::position_residue(Some(position), original),
        Some(result)
    );
    assert_eq!(
        wire_live::position_residue(Some(position), original.next_up()),
        None
    );
    assert_eq!(
        wire_live::position_residue(Some(position.next_down()), original),
        None
    );
    Ok(())
}

#[test]
fn only_a_matching_integer_display_can_explain_a_failed_probe() {
    assert!(rounded_probe(31, 41.05, Some(" 41"), 41.));
    assert!(!rounded_probe(31, 41., Some(" 41"), 41.));
    assert!(!rounded_probe(31, 41.05, Some(" 42"), 41.));
    assert!(!rounded_probe(31, 41.51, Some(" 41"), 41.));
    assert!(!rounded_probe(31, 41.05, None, 41.));
    assert!(!rounded_probe(42, 41.05, Some(" 41"), 41.));
}

#[test]
fn replay_preserves_mixed_position_and_value_reversals() -> Result<()> {
    let mut session = Rig::new()?.session()?;
    for (address, algorithm, control) in
        [(MIX, "SpaceTime", "Delay B"), (SIZE, "HotSawz", "Attack")]
    {
        let target = session
            .targets
            .iter_mut()
            .find(|t| t.address == address)
            .unwrap();
        target.algorithm = algorithm.into();
        target.control = control.into();
    }
    let request = LiveRequest::Exercise {
        changes: vec![change("Delay B", 21.), change("Attack", 33.)],
    };
    let plan = session.plan(&request)?;
    assert_eq!(plan.review()["steps"][1]["mode"], "display");
    assert_eq!(plan.review()["steps"][3]["mode"], "display");
    // The earlier exercise used position only for the second restoration.
    let hint = json!({"steps":[{}, {}, {}, {"mode":"position"}]});
    let earlier = session.build(&request, Some(&hint))?;
    let mut review = earlier.review().clone();
    let replay = session.replay_plan(&request, &serde_json::to_vec_pretty(&review)?)?;
    assert!(replay.steps.iter().all(|step| step.request.is_none()));
    review["steps"][3]["to"] = json!(101);
    assert!(
        session
            .replay_plan(&request, &serde_json::to_vec_pretty(&review)?)
            .is_err()
    );
    Ok(())
}

#[test]
fn replay_cannot_release_writes_and_a_verified_pair_can_close_an_interruption() -> Result<()> {
    let rig = Rig::new()?;
    let mut session = rig.session()?;
    let request = LiveRequest::Exercise {
        changes: vec![change("Mix", 21.), change("Size", 33.)],
    };
    let plan = session.plan(&request)?;
    let mut bytes = serde_json::to_vec_pretty(plan.review())?;
    let mut replay = session.replay_plan(&request, &bytes)?;
    assert!(
        replay
            .authorize(&session, &id(&plan), &rig.clean()?)
            .is_err()
    );
    assert!(replay.next_write().is_err());
    bytes.push(b' ');
    assert!(session.replay_plan(&request, &bytes).is_err());
    let moved = rig.marked(&[(MIX, 21.)])?;
    let back = rig.marked(&[])?;
    replay.observe(&rig.events(MIX, 21), &moved, Some(&moved))?;
    replay.observe(&rig.events(MIX, 16), &back, None)?;
    let result = replay.interrupted(&mut session, rig.read(&back)?)?;
    assert_eq!(result["interrupted_after"], 2);
    assert_eq!(result["verification"]["working_restored"], true);
    assert_eq!(result["verification"]["steps"].as_array().unwrap().len(), 2);
    assert_eq!(reversal_digest(session.restored()?), result["result_id"]);
    Ok(())
}

#[test]
fn exercise_and_replay_bind_repeat_and_exact_reverse_to_same_receipt() -> Result<()> {
    let rig = Rig::new()?;
    let first = rig.marked(&[(MIX, 21.)])?;
    let back = snapshot(&rig.selection.before, None, &[])?;
    let mut receipts = vec![];
    for authorized in [true, false] {
        let mut session = rig.session()?;
        let mut plan = session.plan(&exercise())?;
        let key = id(&plan);
        assert_eq!(plan.len(), 2);
        assert!(plan.needs_repeat());
        assert_eq!(plan.review()["steps"][1]["mode"], "display");
        assert_eq!(plan.review()["steps"][1]["to"], 16.);
        assert_eq!(plan.review()["require_restoration"], true);
        if authorized {
            plan.authorize(&session, &key, &rig.clean()?)?;
            plan.next_write()?;
            assert!(plan.next_write().is_err());
        }
        plan.observe(&rig.events(MIX, 21), &first, Some(&first))?;
        assert!(!plan.needs_repeat());
        if authorized {
            plan.next_write()?;
        } else {
            assert!(plan.next_write().is_err());
            assert!(plan.authorize(&session, &key, &rig.clean()?).is_err());
        }
        plan.observe(&rig.events(MIX, 16), &back, None)?;
        assert!(plan.next_write().is_err());
        let done = plan.finish(&mut session, rig.read(&back)?)?;
        assert_eq!(done["verification"]["zero_write_repeats"], 1);
        assert_eq!(
            done["verification"]["steps"][0]["repeat_sha256"],
            digest(&first)
        );
        assert_eq!(done["verification"]["working_restored"], true);
        assert_eq!(done["result_id"], reversal_digest(session.restored()?));
        let observed = session.inventory_reversals(&[])?;
        assert_eq!(observed.get(&MIX), Some(&("verified_pair", false)));
        let mut reference = rig.session()?;
        let prior = std::slice::from_ref(&session);
        assert_eq!(
            reference.inventory_reversals(prior)?[&MIX],
            ("verified_pair", true)
        );
        assert!(session.inventory_reversals(prior).is_err());
        reference.baseline.push(0);
        assert!(reference.inventory_reversals(prior).is_err());
        reference.baseline.pop();
        reference.source["name"] = "Another".into();
        assert!(reference.inventory_reversals(prior).is_err());

        // A rejected display in an otherwise exact reversal only suppresses
        // the matching trial. Never infer permission to edit from that proof.
        let mut row = json!({"address": MIX, "algorithm":"Effect","control":"Menu",
            "side":"A","current":0.0,"position":0.0});
        let mut rejected = row.clone();
        rejected["position_trial_blocker"] = "unconfirmed_object_grid".into();
        row["standalone_trial"] = true.into();
        row["position_trial"] = json!({"value":0.75});
        let mut report = json!({"read_only_controls":[row, row, row, row], "controls":[row]});
        report["read_only_controls"][1]["side"] = "B".into();
        report["read_only_controls"][2]["current"] = 1.into();
        report["read_only_controls"][3]["position"] = 0.5.into();
        let before = report.clone();
        let mut empty = rig.session()?;
        empty.read_only.push(rejected.clone());
        empty.exclude_unconfirmed_inventory_trials(&mut report);
        assert_eq!(report, before);
        session.read_only.push(rejected.clone());
        session.exclude_unconfirmed_inventory_trials(&mut report);
        assert_eq!(report["read_only_controls"][0], rejected);
        for index in 1..4 {
            assert_eq!(
                report["read_only_controls"][index],
                before["read_only_controls"][index]
            );
        }
        assert_eq!(report["controls"], before["controls"]);
        receipts.push(done);
    }
    assert_eq!(receipts[0], receipts[1]);
    Ok(())
}

#[test]
fn rechecked_probe_requires_two_complete_reads_and_only_permits_restoration() -> Result<()> {
    let rig = Rig::new()?;
    let mut session = rig.session()?;
    let first = rig.marked(&[(MIX, 21.)])?;
    let other = rig.marked(&[(MIX, 22.)])?;
    let forward = rig.events(MIX, 21);
    let mut sent = session.plan(&exercise())?;
    sent.authorize(&session, &id(&sent), &rig.clean()?)?;
    sent.next_write()?;
    assert!(
        sent.rechecked_probe(
            &mut session,
            &forward,
            rig.read(&first)?,
            &first,
            rig.read(&first)?,
            &first
        )
        .is_err()
    );
    for (events, observed, repeated) in [
        (&rig.events(MIX, 22), &first, &first),
        (&forward, &other, &first),
        (&forward, &first, &other),
    ] {
        let replay = session.plan(&exercise())?;
        assert!(
            replay
                .rechecked_probe(
                    &mut session,
                    events,
                    rig.read(observed)?,
                    observed,
                    rig.read(repeated)?,
                    repeated
                )
                .is_err()
        );
    }
    let mut changed = rig.read(&first)?;
    changed
        .inventory
        .entries
        .insert(1, changed.inventory.entries[&99].clone());
    let replay = session.plan(&exercise())?;
    assert!(
        replay
            .rechecked_probe(
                &mut session,
                &forward,
                rig.read(&first)?,
                &first,
                changed,
                &first
            )
            .is_err()
    );
    let replay = session.plan(&exercise())?;
    let prefix = replay.rechecked_probe(
        &mut session,
        &forward,
        rig.read(&first)?,
        &first,
        rig.read(&first)?,
        &first,
    )?;
    assert_eq!(prefix["rechecked_probe"]["step"], 1);
    assert_eq!(prefix["verification"]["working_restored"], false);
    assert!(session.plan(&exercise()).is_err());
    assert!(session.plan(&request(21.)).is_err());
    assert!(session.restored().is_err());
    let mut back = session.plan(&LiveRequest::Restore {})?;
    assert_eq!(back.len(), 1);
    assert!(session.inventory_reversals(&[]).is_err());
    let home = rig.marked(&[])?;
    back.observe(&rig.events(MIX, 16), &home, None)?;
    back.finish(&mut session, rig.read(&home)?)?;
    assert_eq!(
        session.inventory_reversals(&[])?[&MIX].0,
        "two_reads_and_separate_restoration"
    );
    Ok(())
}

#[test]
fn declared_decimal_endpoint_survives_live_preview_without_float_tolerance() -> Result<()> {
    let rig = Rig::new()?;
    let mut session = rig.session()?;
    let knob = session
        .targets
        .iter_mut()
        .find(|t| t.address == MIX)
        .unwrap();
    knob.min = 0.2;
    knob.max = 100.;
    knob.mode = "float".into();
    knob.step = Some(0.1);
    assert_eq!(session.plan(&request(0.2))?.len(), 1);
    assert_eq!(session.plan(&request(f64::from(0.2_f32)))?.len(), 1);
    for n in [f64::NAN, 0.1, 0.1999999999, 0.2000000001, 100.0000001] {
        assert!(session.plan(&request(n)).is_err());
    }
    Ok(())
}

#[test]
fn working_only_knob_is_reported_before_an_edit_and_until_exact_reversal() -> Result<()> {
    let rig = Rig::new()?;
    let mut session = rig.session()?;
    // The live address still exists but has no independent saved field.
    session
        .targets
        .iter_mut()
        .find(|t| t.address == MIX)
        .unwrap()
        .draft_control = None;
    let report = session.controls_with_saving(&rig.library)?;
    let mix = report["controls"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["address"] == json!(MIX))
        .unwrap();
    assert_eq!(mix["save_probe"], "no_native_field");
    assert!(
        !report["save_coverage"]["test_revision"]["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["control"] == "Mix" && c["side"] == "A")
    );
    let mut plan = session.plan(&request(21.))?;
    let before = plan.preview_with_saving(&session, &rig.library)?;
    assert_eq!(before["edit_id"], id(&plan));
    assert_eq!(
        before["save_projection"],
        json!({
            "status":"working_only", "net_changes":1, "combination_only":false,
            "blocked_changes":[{"side":"A","control":"Mix"}]
        })
    );
    let first = rig.marked(&[(MIX, 21.)])?;
    plan.observe(&rig.events(MIX, 21), &first, None)?;
    plan.finish(&mut session, rig.read(&first)?)?;
    assert_eq!(
        session.controls_with_saving(&rig.library)?["save_projection"],
        before["save_projection"]
    );
    let change_size = LiveRequest::Change {
        changes: vec![change("Size", 33.)],
    };
    let combined = session
        .plan(&change_size)?
        .preview_with_saving(&session, &rig.library)?;
    assert_eq!(combined["save_projection"]["status"], "working_only");
    assert_eq!(combined["save_projection"]["net_changes"], 2);
    assert_eq!(
        combined["save_projection"]["blocked_changes"],
        before["save_projection"]["blocked_changes"]
    );
    let revert = LiveRequest::Change {
        changes: vec![change("Mix", 16.), change("Size", 33.)],
    };
    let revised = session
        .plan(&revert)?
        .preview_with_saving(&session, &rig.library)?;
    assert_eq!(
        revised["save_projection"],
        json!({"status":"native_roundtrip","net_changes":1})
    );
    // A separate unstored timing control must still be visible when a
    // working-only edit already blocks native projection.
    session.read_only.push(
        json!({"side":"A","algorithm":"VocalShift","address":[0,6,14],
        "control":"Delay C","tempo_sync":false,"linked":{},"comparison":"exact",
        "saved":17.,"reason":"linked_time_or_rate"}),
    );
    let mixed = session
        .plan(&change_size)?
        .preview_with_saving(&session, &rig.library)?;
    assert_eq!(mixed["save_projection"]["status"], "working_only");
    assert_eq!(
        mixed["save_projection"]["recall_checks"][0]["known_intermittent_recall"],
        true
    );
    Ok(())
}

#[test]
fn only_exact_replayed_first_batch_with_two_full_reads_can_be_unwound() -> Result<()> {
    let rig = Rig::new()?;
    let mut session = rig.session()?;
    let req = LiveRequest::Change {
        changes: vec![change("Mix", 21.), change("Size", 33.)],
    };
    let mut ordinary = session.plan(&req)?;
    let review = serde_json::to_vec_pretty(ordinary.review())?;
    let first = rig.marked(&[(MIX, 21.)])?;
    let second = rig.marked(&[(MIX, 21.), (SIZE, 33.)])?;
    let forward = rig.events(MIX, 21);
    ordinary.observe(&forward, &first, None)?;
    assert!(
        ordinary
            .rechecked_change(&mut session, rig.read(&first)?, rig.read(&first)?)
            .is_err()
    );
    let empty = session.replay_plan(&req, &review)?;
    assert!(
        empty
            .rechecked_change(&mut session, rig.read(&first)?, rig.read(&first)?)
            .is_err()
    );
    let replay = |s: &LiveSession| -> Result<LiveRevision> {
        let mut plan = s.replay_plan(&req, &review)?;
        plan.observe(&forward, &first, None)?;
        Ok(plan)
    };
    assert!(
        replay(&session)?
            .rechecked_change(&mut session, rig.read(&first)?, rig.read(&second)?)
            .is_err()
    );
    assert!(
        replay(&session)?
            .rechecked_change(&mut session, rig.read(&second)?, rig.read(&second)?)
            .is_err()
    );
    let mut drift = rig.read(&first)?;
    drift
        .inventory
        .entries
        .insert(1, drift.inventory.entries[&99].clone());
    assert!(
        replay(&session)?
            .rechecked_change(&mut session, rig.read(&first)?, drift)
            .is_err()
    );
    let prefix =
        replay(&session)?.rechecked_change(&mut session, rig.read(&first)?, rig.read(&first)?)?;
    assert_eq!(prefix["interrupted_after"], 1);
    assert_eq!(prefix["restoration_required"], true);
    assert_eq!(prefix["verification"]["working_restored"], false);
    assert_eq!(session.controls()?["restoration_required"], true);
    let controls = session.controls_with_saving(&rig.library)?;
    assert!(controls["save_coverage"]["test_revision"].is_null());
    assert_eq!(
        controls["save_projection"]["status"],
        "restoration_required"
    );
    assert!(session.tone().is_err());
    assert!(session.plan(&req).is_err());
    assert!(session.restored().is_err());
    assert!(session.refresh(rig.read(&first)?).is_err());
    let mut back = session.plan(&LiveRequest::Restore {})?;
    assert_eq!(back.len(), 1);
    assert_eq!(back.review()["revision_id"], prefix["result_id"]);
    assert!(back.next_write().is_err());
    back.authorize(&session, &id(&back), &rig.read(&first)?)?;
    back.next_write()?;
    let clean = rig.marked(&[])?;
    back.observe(&rig.events(MIX, 16), &clean, None)?;
    let done = back.finish(&mut session, rig.read(&clean)?)?;
    assert_eq!(done["result_id"], reversal_digest(session.restored()?));
    // All steps without a receipt are still restoration-only. No repeated
    // delivery or conversion to a completed change after a failed writer.
    let mut session = rig.session()?;
    let mut full = replay(&session)?;
    full.observe(&rig.events(SIZE, 33), &second, None)?;
    let report = full.rechecked_change(&mut session, rig.read(&second)?, rig.read(&second)?)?;
    assert_eq!(report["interrupted_after"], 2);
    assert_eq!(session.plan(&LiveRequest::Restore {})?.len(), 2);
    assert!(session.plan(&req).is_err());
    Ok(())
}

#[test]
fn only_replayed_exercise_prefix_permits_a_new_restore_review() -> Result<()> {
    let rig = Rig::new()?;
    let mut session = rig.session()?;
    let first = rig.marked(&[(MIX, 21.)])?;
    let forward = rig.events(MIX, 21);
    // A sent request cannot serve as an independently reconstructed prefix.
    let mut sent = session.plan(&exercise())?;
    sent.authorize(&session, &id(&sent), &rig.clean()?)?;
    sent.next_write()?;
    sent.observe(&forward, &first, Some(&first))?;
    assert!(sent.interrupted(&mut session, rig.read(&first)?).is_err());
    let mut partial = session.plan(&exercise())?;
    partial.observe(&forward, &first, Some(&first))?;
    assert!(partial.finish(&mut session, rig.read(&first)?).is_err());
    let mut change = session.plan(&request(21.))?;
    change.observe(&forward, &first, None)?;
    assert!(change.interrupted(&mut session, rig.read(&first)?).is_err());
    let mut replay = session.plan(&exercise())?;
    replay.observe(&forward, &first, Some(&first))?;
    let interrupted = replay.interrupted(&mut session, rig.read(&first)?)?;
    assert_eq!(interrupted["interrupted_after"], 1);
    assert_eq!(interrupted["reconstructed_from_observations"], true);
    assert_eq!(interrupted["verification"]["working_restored"], false);
    assert!(session.plan(&request(16.)).is_err());
    assert!(session.plan(&exercise()).is_err());
    assert!(session.restored().is_err());
    let mut restore = session.plan(&LiveRequest::Restore {})?;
    assert_eq!(restore.len(), 1);
    assert_eq!(restore.review()["revision_id"], interrupted["result_id"]);
    assert!(restore.next_write().is_err());
    restore.authorize(&session, &id(&restore), &rig.read(&first)?)?;
    restore.next_write()?;
    let back = rig.marked(&[])?;
    restore.observe(&rig.events(MIX, 16), &back, None)?;
    let done = restore.finish(&mut session, rig.read(&back)?)?;
    assert_eq!(done["result_id"], reversal_digest(session.restored()?));
    assert_eq!(
        session.inventory_reversals(&[])?[&MIX].0,
        "repeat_and_separate_restoration"
    );
    assert_eq!(session.plan(&request(21.))?.len(), 1);
    Ok(())
}

#[test]
fn failed_observation_halts_the_exercise_and_keeps_the_prior_revision() -> Result<()> {
    let rig = Rig::new()?;
    let mut session = rig.session()?;
    let original = session.controls()?;
    let fresh = rig.clean()?;
    let first = rig.marked(&[(MIX, 21.)])?;
    let forward = rig.events(MIX, 21);
    let wrong = rig.events(MIX, 22);
    let unmarked = snapshot(&rig.selection.before, None, &[(MIX, 21.)])?;
    let collateral = rig.marked(&[(MIX, 21.), (SIZE, 32.)])?;
    let mut different = rig.selection.before.clone();
    different.entries.insert(1, different.entries[&99].clone());
    let other_list = snapshot(&different, Some(1), &[(MIX, 21.)])?;
    for (events, working, repeat) in [
        (&forward, &first, None),
        (&forward, &first, Some(&collateral)),
        (&wrong, &first, Some(&first)),
        (&forward, &unmarked, Some(&unmarked)),
        (&forward, &collateral, Some(&collateral)),
        (&forward, &other_list, Some(&other_list)),
    ] {
        let mut plan = session.plan(&exercise())?;
        plan.authorize(&session, &id(&plan), &fresh)?;
        plan.next_write()?;
        assert!(
            plan.observe(events, working, repeat.map(Vec::as_slice))
                .is_err()
        );
        assert!(plan.observe(&forward, &first, Some(&first)).is_err());
        assert!(plan.next_write().is_err());
        assert!(plan.finish(&mut session, rig.read(&first)?).is_err());
    }
    let mut unexpected = session.plan(&request(21.))?;
    assert!(unexpected.observe(&forward, &first, Some(&first)).is_err());
    for mut after in [rig.read(&first)?, rig.clean()?] {
        if after.working.edit_marker == Some(1) {
            after
                .inventory
                .entries
                .insert(1, after.inventory.entries[&99].clone());
        }
        let mut plan = session.plan(&request(21.))?;
        plan.observe(&forward, &first, None)?;
        assert!(plan.finish(&mut session, after).is_err());
    }
    assert_eq!(session.controls()?, original);
    Ok(())
}
