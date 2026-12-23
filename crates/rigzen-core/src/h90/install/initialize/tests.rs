use super::*;

fn occupied() -> Result<Playlist> {
    let mut target = scene_targets()?;
    let old = target.entries[&1].clone();
    let blank = target.entries[&2].clone();
    target.entries.insert(1, blank);
    target.entries.insert(94, old);
    Ok(target)
}

#[test]
fn imported_init_requires_canonical_bytes_and_three_unique_device_ids() -> Result<()> {
    let target = occupied()?;
    let plan = Initialization::prepare(&target, 94, None)?;
    let mut ids = plan.candidate.ids.clone();
    ids.program = synthetic("imported program");
    ids.sides = [synthetic("imported A"), synthetic("imported B")];
    let observed = |ids: &Ids, alter_label: bool| -> Result<Playlist> {
        let mut state = target.clone();
        let mut raw = builder::empty(ids)?;
        if alter_label {
            let at = raw.windows(7).position(|v| v == b"Default").unwrap();
            raw[at] = b'X';
        }
        let entry = Entry::decode_target(raw.into(), target.device_profile()?)?;
        assert!(
            !entry.blank,
            "an isolated saved file cannot establish a blank"
        );
        state.entries.insert(94, entry);
        state.recognize_imported_inits()?;
        Ok(state)
    };
    let after = observed(&ids, false)?;
    let saved = &after.entries[&94];
    let reply = packet::simulated_response(&target.list, 94, &target.entries[&94], saved)?;
    plan.check_after(&after, Some(&reply))?;
    assert!(Initialization::prepare(&after, 94, None)?.frame.is_none());
    assert!(observed(&ids, true)?.init_digest(94).is_err());
    for replacement in [
        EMPTY.to_owned(),
        ids.program.clone(),
        ids.sides[0].clone(),
        ids.references[0].clone(),
        target.entries[&99].ids.program.clone(),
    ] {
        let mut bad = ids.clone();
        bad.sides[1] = replacement;
        assert!(observed(&bad, false)?.init_digest(94).is_err());
    }
    for replacement in [
        plan.candidate.ids.program.clone(),
        target.entries[&94].ids.program.clone(),
        target.entries[&94].ids.sides[0].clone(),
    ] {
        let mut reused = ids.clone();
        reused.sides[1] = replacement;
        assert!(plan.check_after(&observed(&reused, false)?, None).is_err());
    }
    Ok(())
}

#[test]
fn round_trip_and_idempotence_preserve_the_other_98_entries() -> Result<()> {
    for slot in [1, 94, 99] {
        let mut target = occupied()?;
        if slot == 99 {
            // Keep an independently verified working program on a different row.
            let active = target.entries[&99].clone();
            target.entries.insert(2, active);
            target.working = Some(2);
        }
        if slot != 94 {
            let example = target.entries[&94].clone();
            target.entries.insert(slot, example);
            target.entries.insert(94, target.entries[&3].clone());
        }
        let plan = Initialization::prepare(&target, slot, None)?;
        assert_eq!(plan.preview()["operation"], "initialize");
        assert_eq!(plan.simulate()?["repeat_configuration_writes"], 0);
        let raw = plan.candidate();
        assert!(Entry::decode(raw.into())?.blank);
        assert_eq!(
            plan.compare_reference(&target, 3)?["encoding_matches"],
            true
        );
        assert!(plan.compare_reference(&target, slot).is_err());
        let review = Initialization::prepare(&target, slot, Some(raw))?;
        assert_eq!(review.preview(), plan.preview());
        let frame = plan.frame.as_ref().unwrap();
        assert_eq!(packet::decode_init(frame, &target.list, slot)?, raw);
        assert!(packet::decode(frame, &target.list, slot).is_err());
        assert!(packet::decode_init(frame, &target.list, 5).is_err());
        assert!(packet::decode_init(frame, &synthetic("other"), slot).is_err());
        let mut damaged = frame.clone();
        damaged[9] ^= 1;
        assert!(packet::decode_init(&damaged, &target.list, slot).is_err());
        assert!(packet::encode_init(&target.list, slot, &target.entries[&slot].raw).is_err());
    }
    Ok(())
}

#[test]
fn no_op_and_unsafe_destinations_cannot_obtain_a_permit() -> Result<()> {
    let target = occupied()?;
    let blank = Initialization::prepare(&target, 3, None)?;
    assert_eq!(blank.simulate()?["simulated_saves"], 0);
    assert!(blank.frame.is_none());
    let id = blank.id.clone();
    assert!(blank.authorize(&id, true, true, true).is_err());
    for n in [0, 99, 100] {
        assert!(Initialization::prepare(&target, n, None).is_err());
    }
    let plan = Initialization::prepare(&target, 94, None)?;
    let staged = Some(plan.candidate());
    for (replace, mute, clean) in [
        (false, true, true),
        (true, false, true),
        (true, true, false),
    ] {
        assert!(
            Initialization::prepare(&target, 94, staged)?
                .authorize(&plan.id, replace, mute, clean)
                .is_err()
        );
    }
    let restaged = Initialization::prepare(&target, 94, None)?;
    assert_eq!(plan.attempt_id(), restaged.attempt_id());
    assert!(restaged.authorize(&plan.id, true, true, true).is_err());
    assert!(Initialization::prepare(&target, 94, Some(&target.entries[&94].raw)).is_err());
    let mut changed = plan.candidate().to_vec();
    *changed.last_mut().unwrap() ^= 1;
    assert!(Initialization::prepare(&target, 94, Some(&changed)).is_err());
    for change in 0..5 {
        let mut bad = target.clone();
        match change {
            0 => bad.edit_marker = Some(1),
            1 => bad.working_controls = None,
            2 => bad.manifest = None,
            3 => bad.profile = None,
            _ => {
                bad.entries.insert(95, bad.entries[&94].clone());
            }
        }
        assert!(Initialization::prepare(&bad, 94, None).is_err());
    }
    Ok(())
}

struct Probe {
    state: Playlist,
    intent: Option<Vec<u8>>,
    response: Option<Vec<u8>>,
    calls: Vec<CaptureStep>,
    sends: usize,
    drift: bool,
    lose_reply: bool,
    fail_journal: bool,
}
impl Probe {
    fn new(target: &Playlist) -> Self {
        Self {
            state: target.clone(),
            intent: None,
            response: None,
            calls: vec![],
            sends: 0,
            drift: false,
            lose_reply: false,
            fail_journal: false,
        }
    }
}
impl Delivery for Probe {
    fn observe(&mut self, step: CaptureStep) -> Result<Playlist> {
        self.calls.push(step);
        if self.drift && step == CaptureStep::Check {
            self.state.working_sha256 = digest(b"new working state");
        }
        Ok(self.state.clone())
    }
    fn journal(&mut self, intent: &Value) -> Result<()> {
        ensure!(!self.fail_journal, "failed journal");
        assert!(self.intent.is_none());
        self.intent = Some(serde_json::to_vec_pretty(intent)?);
        Ok(())
    }
    fn submit(&mut self, request: Submission<'_>) -> Result<Vec<u8>> {
        assert!(self.intent.is_some());
        assert_eq!(self.sends, 0);
        self.sends += 1;
        let raw = packet::decode_init(request.into_bytes(), &self.state.list, 94)?;
        let saved = Entry::decode_target(raw.into(), self.state.device_profile()?)?;
        let response =
            packet::simulated_response(&self.state.list, 94, &self.state.entries[&94], &saved)?;
        self.state.entries.insert(94, saved);
        self.state.manifest = Some(digest(b"new observations"));
        ensure!(!self.lose_reply, "no response");
        self.response = Some(response.clone());
        Ok(response)
    }
}

#[test]
fn readback_and_journal_bind_the_exact_transition_even_when_the_acknowledgement_is_lost()
-> Result<()> {
    let target = occupied()?;
    let plan = Initialization::prepare(&target, 94, None)?;
    let authorize = || {
        Initialization::prepare(&target, 94, Some(plan.candidate()))?
            .authorize(&plan.id, true, true, true)
    };
    let mut session = Probe::new(&target);
    let result = authorize()?.deliver(&mut session)?;
    assert_eq!(session.sends, 1);
    assert_eq!(result["other_slots_unchanged"], 98);
    let after = &session.state;
    assert!(after.init_digest(94).is_ok());
    assert!(Initialization::prepare(after, 94, None)?.frame.is_none());
    let check = |s: &Playlist| {
        plan.verify(
            &target,
            session.intent.as_deref().unwrap(),
            s,
            session.response.as_deref(),
        )
    };
    assert_eq!(check(after)?, result);
    assert!(check(&target).is_err());
    assert!(plan.verify(&target, b"{}", after, None).is_err());
    assert!(
        plan.verify(
            &target,
            session.intent.as_deref().unwrap(),
            after,
            Some(b"bad")
        )
        .is_err()
    );
    for change in 0..5 {
        let mut bad = after.clone();
        match change {
            0 => bad.working_sha256 = digest(b"working edit"),
            1 => bad.edit_marker = Some(1),
            2 => {
                bad.entries.insert(95, bad.entries[&94].clone());
            }
            3 => {
                bad.entries.insert(94, bad.entries[&95].clone());
            }
            _ => bad.list = synthetic("different playlist"),
        }
        assert!(check(&bad).is_err());
    }
    let mut missing = Probe::new(&target);
    missing.lose_reply = true;
    assert!(authorize()?.deliver(&mut missing).is_err());
    assert_eq!(missing.sends, 1);
    assert!(missing.calls == [CaptureStep::Before, CaptureStep::Check, CaptureStep::After]);
    let observed = plan.verify(
        &target,
        missing.intent.as_deref().unwrap(),
        &missing.state,
        None,
    )?;
    assert_eq!(observed["verified_saved_init"], true);
    assert_eq!(observed["delivery_confirmed"], false);
    for change in 0..3 {
        let mut stopped = Probe::new(&target);
        match change {
            0 => stopped.drift = true,
            1 => stopped.fail_journal = true,
            _ => stopped.state.edit_marker = Some(1),
        }
        assert!(authorize()?.deliver(&mut stopped).is_err());
        assert_eq!(stopped.sends, 0);
    }
    Ok(())
}
