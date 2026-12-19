use super::*;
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

// Start with a real draft and a synthetic selection receipt. Rebuild the
// wire frames and the full inventory independently for each observation.
pub(super) struct Rig {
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

fn exercise() -> LiveRequest {
    LiveRequest::Exercise {
        changes: vec![change("Mix", 21.)],
    }
}

fn id(plan: &LiveRevision) -> String {
    plan.review()["edit_id"].as_str().unwrap().into()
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
    assert!(
        restore.review()["steps"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["mode"] == "position" && s["reverse"] == true)
    );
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
    assert_eq!(done["result_id"], proof.digest);
    rig.draft
        .library_restored_return(&rig.selection.before, &rig.selection, 99, &proof)?;
    // Even after the return the original review chain has expired.
    assert!(stale.authorize(&session, &key, &fresh).is_err());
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
    assert_eq!(session.restored()?.digest, result["result_id"]);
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
        assert_eq!(plan.review()["steps"][1]["mode"], "position");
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
        assert_eq!(done["result_id"], session.restored()?.digest);
        receipts.push(done);
    }
    assert_eq!(receipts[0], receipts[1]);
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
    assert_eq!(done["result_id"], session.restored()?.digest);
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
