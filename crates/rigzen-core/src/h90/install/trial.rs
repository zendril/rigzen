//! A trial is one new series combination of independently reviewed sides.
//! A target must supply independently rebuilt saved examples on the same
//! sides, including each requested assignment target. Drafts and private
//! references alone confer no permission. Reuse the ordinary INIT protocol.
use super::*;
use crate::h90::{models::BOOK, tone::Tone};

pub struct PairTrial {
    document: Definition,
    yaml: String,
}

impl PairTrial {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let (document, yaml) = Tone::trial_candidate(bytes)?;
        Ok(Self { document, yaml })
    }

    pub fn yaml(&self) -> &str {
        &self.yaml
    }

    fn identity(&self) -> Result<String> {
        Ok(digest(&serde_json::to_vec(&(
            "rigzen.h90.pair_trial.v1",
            &self.yaml,
        ))?))
    }

    /// Review only the program matching this complete trial. Require a
    /// unique, fully supported original so a later return is checkable.
    pub fn selection<'a>(&self, saved: &'a Playlist, slot: u8) -> Result<Selection<'a>> {
        evidence(saved, &self.document)?;
        Selection::trial(saved, slot, &self.document, &self.identity()?, false)
    }

    /// Revalidate the entire first recall and bind the next program change
    /// to exactly the original, clean saved program. No save or import.
    pub fn return_selection<'a>(
        &self,
        saved: &Playlist,
        first: &'a RecallObservation,
        slot: u8,
    ) -> Result<Selection<'a>> {
        ensure!(
            saved.working == Some(slot),
            "return requires the exact original H90 position"
        );
        let selected = first.after.working.context("missing H90 trial selection")?;
        let review = self.selection(saved, selected)?;
        review.verify(first)?;
        let original = Definition::read(&saved.entries[&slot].raw)?;
        let id = digest(&serde_json::to_vec(&(
            "rigzen.h90.pair_return.v1",
            review.preview(),
        ))?);
        Selection::trial(&first.after, slot, &original, &id, true)
    }

    pub fn plan(&self, target: &Playlist, slot: u8) -> Result<Plan> {
        let policy = Policy {
            allowed: [slot].into(),
            init_sha256: Some(target.init_digest(slot)?),
        };
        let trial = evidence(target, &self.document)?;
        let source = self.identity()?;
        let mut plan = target.plan(
            &source,
            &BTreeMap::from([(slot, self.document.clone())]),
            &policy,
        )?;
        ensure!(
            plan.review["can_stage"] == true && plan.only_create()? == slot,
            "H90 trial requires an unclaimed inactive INIT destination and clean target: {}",
            plan.review["blockers"]
        );
        plan.pair_trial = true;
        plan.review
            .as_object_mut()
            .context("invalid H90 trial plan")?
            .remove("plan_id");
        plan.review["pair_trial"] = trial;
        plan.review["plan_id"] = digest(&serde_json::to_vec(&plan.review)?).into();
        Ok(plan)
    }

    /// Exercise the real encoder, one-submission transaction and exact saved
    /// comparison in memory. No staged bytes or authorization are returned.
    pub fn rehearse(&self, target: &Playlist, slot: u8) -> Result<Value> {
        self.simulation(target, slot, false)
    }

    /// The synthetic archive, stage and identifiers cannot leave this
    /// function. No permit is constructed, even for an exact comparison.
    pub fn simulate_clean(&self, target: &Playlist, slot: u8) -> Result<Value> {
        ensure!(
            target.edit_marker == Some(1) && target.checked_working().is_some(),
            "a clean simulation requires marker 1 and matching supported controls and performance"
        );
        let mut synthetic = target.clone();
        synthetic.manifest = Some(digest(b"simulation only: synthetic H90 archive"));
        synthetic.working_sha256 = digest(b"simulation only: assumed clean H90 selection");
        synthetic.edit_marker = None;
        ensure!(
            target.fingerprint()? != synthetic.fingerprint()?,
            "H90 simulation identity collision"
        );
        self.simulation(&synthetic, slot, true)
    }

    fn simulation(&self, target: &Playlist, slot: u8, assumed_clean: bool) -> Result<Value> {
        let plan = self.plan(target, slot)?;
        let stage = plan.stage(
            target,
            plan.report()["plan_id"]
                .as_str()
                .context("missing H90 plan")?,
        )?;
        let check = plan.simulate_import(&stage, target, &plan.stage_id(&stage)?)?;
        plan.verify_pair_trial(slot)?;
        Ok(
            json!({"slot":slot,"pair":plan.report()["pair_trial"],"simulation":true,
            "assumed_clean":assumed_clean,"device_write_allowed":false,
            "actual_blockers":if assumed_clean {vec!["working_edit_marker"]}else{vec![]},
            "simulated_submissions":check["submission_count"],"saved_settings_compared":check["saved"]["saved_files_match"],
            "other_slots_unchanged":check["saved"]["other_slots_unchanged"],"working_unchanged":check["saved"]["working_unchanged"],
            "device_access":false,"saved":false,"hardware_verified":false,"recall_verified":false}),
        )
    }
}

fn evidence(target: &Playlist, proposed: &Definition) -> Result<Value> {
    let profile = target
        .profile
        .as_ref()
        .context("H90 pair trials require a device-bound target")?;
    ensure!(
        target.edit_marker.is_none(),
        "H90 working edit marker present. Preserve the working state"
    );
    ensure!(
        target.manifest.is_some() && target.working.is_some() && target.checked_working().is_some(),
        "H90 pair trials require a clean, verified working selection"
    );
    // A trial may only start when the exact original can be verified and
    // uniquely selected for a separately approved return.
    target.require_known_start()?;
    target.require_alternate(target.working.context("missing H90 original selection")?)?;
    let pair = BOOK
        .series_trial(codes(proposed))
        .context("unsupported H90 trial pair")?;
    ensure!(
        proposed.routing == "series" && !creation_supported(proposed),
        "only unregistered series pairs can be trialed"
    );
    let mut supported = [false; 2];
    for entry in target
        .entries
        .values()
        .filter(|row| !row.blank && !row.catalog_only)
    {
        let Some(layout) = BOOK.layout(entry.codes) else {
            continue;
        };
        if !layout.creation_readback.contains(&"series")
            || entry
                .ids
                .references
                .iter()
                .enumerate()
                .any(|(i, id)| profile.effect_name(id) != Some(layout.effects[i]))
        {
            continue;
        }
        let Ok(saved) = Definition::read(&entry.raw) else {
            continue;
        };
        if saved.routing != "series" || saved.encode().is_err() {
            continue;
        }
        for i in 0..2 {
            if layout.effects[i] == pair[i] && saved.covers_trial_side(proposed, i) {
                supported[i] = true;
            }
        }
        if supported == [true, true] {
            break;
        }
    }
    for (side, ok) in ['A', 'B'].into_iter().zip(supported) {
        ensure!(
            ok,
            "missing a verified saved series example of side {side} and its assignment targets"
        );
    }
    Ok(
        json!({"effects":pair,"routing":"series","saved_side_profiles_verified":true,
        "requires_separate_approval":true,"working_edits_allowed":false,
        "hardware_verified":false,"recall_verified":false}),
    )
}

impl Plan {
    pub(super) fn verify_pair_trial(&self, slot: u8) -> Result<()> {
        ensure!(
            self.pair_trial
                && self.before.init_digest(slot)? == self.review["init_sha256"]
                && self.review["pair_trial"] == evidence(&self.before, &self.create[&slot])?,
            "H90 trial evidence changed"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::h90::source::tests::{effects, program};

    const ROOM_SPRING: &str = r#"format: rigzen.h90.draft
version: 1
name: Pair test
routing: series
a:
  algorithm: Room
  assignments: {Diffusion: {expression: [0, 1]}}
b:
  algorithm: Spring
  assignments: {Tremolo Intensity: {hot_switch: 2, end: 0.5}}
"#;
    const ROTARY: &str = r#"format: rigzen.h90.draft
version: 1
name: Single
a:
  algorithm: Rotary
  controls: {Mod Source: Sine, Mod Rate: 0.125}
  assignments: {Horn Speed: {expression: [1, 0]}}
"#;

    fn target() -> Result<Playlist> {
        let room = Definition::read(&program(false, None))?;
        let mut t = super::super::device::tests::guarded_program(&room)?;
        let pair = Definition::read(&effects(true))?;
        let packet = t.bind(98, &pair, true, &mut t.reserved())?;
        let init = t.entries[&98].clone();
        t.manifest = None;
        receive(&mut t, 98, &packet.frame, &init)?;
        t.manifest = Some(digest(b"simulated complete target"));
        Ok(t)
    }

    #[test]
    fn only_independently_verified_trials_can_import_one_new_slot() -> Result<()> {
        let target = target()?;
        for doc in [ROOM_SPRING, ROTARY] {
            let trial = PairTrial::parse(doc.as_bytes())?;
            assert!(Tone::parse(trial.yaml().as_bytes()).is_err());
            assert!(trial.plan(&target, 99).is_err());
            assert!(trial.plan(&target, 98).is_err());
            assert!(trial.plan(&guarded_target()?, 1).is_err());
            let result = trial.rehearse(&target, 1)?;
            assert_eq!(result["other_slots_unchanged"], 98);
            assert_eq!(result["saved_settings_compared"], true);
            assert_eq!(result["working_unchanged"], true);
            assert_eq!(result["simulated_submissions"], 1);
            assert_eq!(result["saved"], false);
            let plan = trial.plan(&target, 1)?;
            let stage = plan.stage(&target, plan.report()["plan_id"].as_str().unwrap())?;
            let replay = PairTrial::parse(trial.yaml().as_bytes())?.plan(&target, 1)?;
            let check = replay.creation(stage)?;
            assert_eq!(
                check.preview()["pair_trial"]["saved_side_profiles_verified"],
                true
            );
            assert!(check.authorize("wrong", true).is_err());
            let policy = Policy {
                allowed: [1].into(),
                init_sha256: Some(target.init_digest(1)?),
            };
            let normal = target.plan("bypass", &BTreeMap::from([(1, trial.document)]), &policy)?;
            let stage = normal.stage(&target, normal.report()["plan_id"].as_str().unwrap())?;
            assert!(normal.creation(stage).is_err());
        }
        Ok(())
    }

    #[test]
    fn trial_selection_and_return_require_exact_matches_and_preserve_every_position() -> Result<()>
    {
        for (doc, count) in [(ROOM_SPRING, 22), (ROTARY, 10)] {
            let before = target()?;
            let trial = PairTrial::parse(doc.as_bytes())?;
            let plan = trial.plan(&before, 1)?;
            let stage = plan.stage(&before, plan.report()["plan_id"].as_str().unwrap())?;
            let frame = packet::encode(&before.list, 1, &stage.programs[&1])?;
            let review = plan.creation(stage)?;
            assert!(review.preview().get("program").is_none());
            assert!(review.preview()["previous"].get("name").is_none());
            let mut saved = before.clone();
            saved.manifest = None;
            receive(&mut saved, 1, &frame, &before.entries[&1])?;
            saved.manifest = Some(digest(b"independent saved read"));
            let reply = packet::simulated_response(
                &before.list,
                1,
                &before.entries[&1],
                &saved.entries[&1],
            )?;
            let intent = serde_json::to_vec_pretty(&review.journal()?)?;
            let (proof, verified) = review.check_saved(&before, &intent, &saved, Some(&reply))?;
            assert!(verified);
            assert_eq!(proof["other_slots_unchanged"], 98);
            assert!(!review.check_saved(&before, &intent, &saved, None)?.1);
            assert!(trial.selection(&before, 1).is_err());
            let first = trial.selection(&saved, 1)?;
            assert_eq!(first.preview()["working_controls_expected"], count);
            assert!(first.preview().get("name").is_none());
            let mut working = saved.clone();
            working.working = Some(1);
            working.working_controls = Some(count);
            working.working_performance =
                Some(builder::performance_example(&saved.entries[&1].raw, 1)?);
            working.working_sha256 = digest(b"working trial");
            let mut log = RecallObservation {
                before: saved.clone(),
                after: working.clone(),
                intent: serde_json::to_vec_pretty(first.preview())?,
            };
            assert_eq!(first.verify(&log)?["saved_positions_compared"], 99);
            assert_eq!(
                log.selection_receipt(1, None)?["working_controls_matched"],
                count
            );
            assert!(trial.return_selection(&saved, &log, 98).is_err());
            let back = trial.return_selection(&saved, &log, 99)?;
            assert_eq!(back.preview()["pair_trial"], "return_to_original");
            assert!(back.preview().get("name").is_none());
            let return_log = RecallObservation {
                before: working,
                after: saved.clone(),
                intent: serde_json::to_vec_pretty(back.preview())?,
            };
            assert_eq!(back.verify(&return_log)?["persistent_write"], false);
            assert_eq!(
                return_log.selection_receipt(99, None)?["saved_positions_compared"],
                99
            );
            let mut false_receipt = return_log.clone();
            false_receipt.intent = log.intent.clone();
            assert!(false_receipt.selection_receipt(99, None).is_err());
            log.after.edit_marker = Some(1);
            assert!(trial.return_selection(&saved, &log, 99).is_err());
            log.after.edit_marker = None;
            log.after.working_controls = Some(count - 1);
            assert!(trial.return_selection(&saved, &log, 99).is_err());
            log.after.working_controls = Some(count);
            log.intent.clear();
            assert!(trial.return_selection(&saved, &log, 99).is_err());
        }
        Ok(())
    }

    #[test]
    fn trial_readback_is_not_authority_for_a_working_edit_or_stale_return() -> Result<()> {
        // Decode both wire messages and all 99 native files on every
        // observation, including stale mapping and routing variants.
        fn observe(
            t: &Playlist,
            slot: u8,
            marker: Option<u8>,
            edit: impl FnOnce(&mut Definition),
        ) -> Result<(WorkingObservation, Playlist)> {
            let syx = builder::working_recall(
                &t.list,
                t.entries.values().map(|e| (&e.ids, e.name.as_str())),
                &t.entries[&slot].raw,
                slot,
                marker,
                &[],
                edit,
            )?;
            WorkingObservation::test_capture(t, syx)
        }
        let mut t = target()?;
        let trial = PairTrial::parse(ROOM_SPRING.as_bytes())?;
        let plan = trial.plan(&t, 4)?;
        let stage = plan.stage(&t, plan.report()["plan_id"].as_str().unwrap())?;
        let frame = packet::encode(&t.list, 4, &stage.programs[&4])?;
        let init = t.entries[&4].clone();
        t.manifest = None;
        receive(&mut t, 4, &frame, &init)?;
        let (_, saved) = observe(&t, 99, None, |_| {})?;
        let (working, selected) = observe(&t, 4, None, |_| {})?;
        let first = trial.selection(&saved, 4)?;
        let mut log = RecallObservation {
            before: saved.clone(),
            intent: serde_json::to_vec_pretty(first.preview())?,
            after: selected.clone(),
        };
        let verified = first.verify(&log)?;
        assert_eq!(verified["working_controls_matched"], 22);
        assert_eq!(verified["working_performance"]["properties_matched"], 39);
        assert_eq!(
            verified["working_performance"]["controller_targets_matched"],
            12
        );
        assert_eq!(verified["saved_positions_compared"], 99);
        assert_eq!(
            log.selection_receipt(4, None)?["working_controls_matched"],
            22
        );
        // A clean experimental readback is evidence of this selection
        // only. Even the original cannot be selected by ordinary means.
        let original = Definition::read(&saved.entries[&99].raw)?;
        let alternate = Definition::read(&saved.entries[&98].raw)?;
        let source = digest(b"ordinary");
        Selection::new(&saved, 98, &alternate, &source)?;
        assert!(selected.checked_working().is_none());
        assert!(selected.require_known_start().is_err());
        assert!(Selection::new(&selected, 98, &alternate, &source).is_err());
        assert!(Selection::new(&selected, 99, &original, &source).is_err());
        assert!(saved.reference_observation(&selected).is_err());
        let mut new_program = original.clone();
        new_program.name = "Ordinary".into();
        let desired = BTreeMap::from([(5, new_program)]);
        let policy = Policy {
            allowed: [5].into(),
            init_sha256: Some(saved.init_digest(5)?),
        };
        assert_eq!(
            saved.plan(&source, &desired, &policy)?.report()["can_stage"],
            true
        );
        let blocked = selected.plan(&source, &desired, &policy)?;
        assert_eq!(blocked.report()["can_stage"], false);
        assert_eq!(
            blocked.report()["blockers"],
            json!([{"slot":5,"reason":"active_pair_trial_requires_verified_return"}])
        );
        assert!(
            blocked
                .stage(&selected, blocked.report()["plan_id"].as_str().unwrap())
                .is_err()
        );
        let returned = trial.return_selection(&saved, &log, 99)?;
        let return_log = RecallObservation {
            before: selected.clone(),
            after: saved.clone(),
            intent: serde_json::to_vec_pretty(returned.preview())?,
        };
        assert_eq!(
            return_log.selection_receipt(99, None)?["saved_positions_compared"],
            99
        );
        returned.verify(&return_log)?;
        Selection::new(&return_log.after, 98, &alternate, &source)?;
        let tone = Tone::parse(crate::h90::tone::WORKING.as_bytes())?;
        let request = br#"{"format":"rigzen.variation","version":1,"h90":{"a":{"algorithm":"Room","controls":{"Mix (%) [mmix]":15}}}}"#;
        assert!(working.parameter_trial(request).is_err());
        assert!(working.tone_start(&tone).is_err());
        assert!(working.tone_update(&tone, None).is_err());
        assert!(working.active_save(&working, &tone, "start", 1).is_err());
        let (marked, _) = observe(&t, 4, Some(1), |_| {})?;
        assert!(marked.active_save(&working, &tone, "start", 1).is_err());
        let (_, wrong_assignment) = observe(&t, 4, None, |d| {
            d.b.algorithm.as_mut().unwrap().assignments.clear()
        })?;
        let (_, wrong_selector) = observe(&t, 4, None, |d| d.routing = "parallel".into())?;
        for changed in [wrong_assignment, wrong_selector] {
            log.after = changed;
            assert!(first.verify(&log).is_err());
            assert!(trial.return_selection(&saved, &log, 99).is_err());
        }
        log.after = selected.clone();
        let mut altered = first.preview().clone();
        altered["slot"] = 3.into();
        log.intent = serde_json::to_vec_pretty(&altered)?;
        assert!(log.selection_receipt(4, None).is_err());
        assert!(trial.return_selection(&saved, &log, 99).is_err());
        log.intent = serde_json::to_vec_pretty(first.preview())?;

        // A different but individually valid post-import archive cannot
        // replace the reviewed one, even after the return was journaled.
        t.entries.insert(97, t.entries[&98].clone());
        let (_, swapped) = observe(&t, 99, None, |_| {})?;
        assert!(trial.return_selection(&swapped, &log, 99).is_err());
        let (_, stale) = observe(&t, 4, None, |_| {})?;
        struct Probe {
            first: Playlist,
            stale: Playlist,
            writes: usize,
            journaled: bool,
        }
        impl RecallTransport for Probe {
            fn observe(&mut self, step: CaptureStep) -> Result<Playlist> {
                Ok(if step == CaptureStep::Before {
                    self.first.clone()
                } else {
                    self.stale.clone()
                })
            }
            fn journal(&mut self, _: &Value) -> Result<()> {
                self.journaled = true;
                Ok(())
            }
            fn select(&mut self, _: ProgramChange) -> Result<()> {
                self.writes += 1;
                Ok(())
            }
        }
        let mut probe = Probe {
            first: selected,
            stale,
            writes: 0,
            journaled: false,
        };
        let back = trial.return_selection(&saved, &log, 99)?;
        let id = back.preview()["selection_id"].as_str().unwrap().to_owned();
        assert!(
            back.deliver(&id, true, true, true, |permit| permit.deliver(&mut probe))
                .is_err()
        );
        assert!(probe.journaled);
        assert_eq!(probe.writes, 0);
        Ok(())
    }

    #[test]
    fn a_trial_cannot_start_without_a_unique_supported_return_destination() -> Result<()> {
        let mut t = target()?;
        let trial = PairTrial::parse(ROOM_SPRING.as_bytes())?;
        trial.plan(&t, 1)?;
        let blank = t.entries.insert(97, t.entries[&99].clone()).unwrap();
        assert!(trial.plan(&t, 1).is_err());
        t.entries.insert(97, blank);
        let candidate = t.bind(97, &trial.document, true, &mut t.reserved())?;
        t.entries.insert(97, candidate.entry);
        t.working = Some(97);
        t.working_controls = Some(22);
        t.working_performance = Some(builder::performance_example(&t.entries[&97].raw, 97)?);
        assert!(t.require_known_start().is_err());
        assert!(t.require_alternate(97).is_err());
        let other = PairTrial::parse(ROTARY.as_bytes())?;
        assert!(other.plan(&t, 1).is_err());
        Ok(())
    }

    #[test]
    fn never_infer_assignments_routes_or_a_clean_destination() -> Result<()> {
        for altered in [
            ROOM_SPRING.replace("series", "parallel"),
            ROOM_SPRING.replace("rigzen.h90.draft", "rigzen.h90"),
            ROOM_SPRING.replace("algorithm: Spring", "algorithm: Room"),
            ROOM_SPRING.replace("hot_switch: 2", "hot_switch: 1"),
            ROOM_SPRING.replace("algorithm: Room", "algorithm: Spring"),
        ] {
            assert!(PairTrial::parse(altered.as_bytes()).is_err());
        }
        let extra = ROOM_SPRING.replace(
            "Diffusion: {expression: [0, 1]}",
            "Mix: {midi_cc: 20, range: [0, 1]}",
        );
        let mut t = target()?;
        assert!(PairTrial::parse(extra.as_bytes())?.plan(&t, 1).is_err());
        let trial = PairTrial::parse(ROOM_SPRING.as_bytes())?;
        t.edit_marker = Some(1);
        assert!(trial.plan(&t, 1).is_err());
        assert!(trial.rehearse(&t, 1).is_err());
        let baseline = t.fingerprint()?;
        let assumed = trial.simulate_clean(&t, 1)?;
        assert_eq!(assumed["assumed_clean"], true);
        assert_eq!(assumed["device_write_allowed"], false);
        assert!(assumed.get("create_id").is_none());
        assert!(assumed.get("save_id").is_none());
        assert!(trial.simulate_clean(&t, 98).is_err());
        assert_eq!(t.edit_marker, Some(1));
        assert_eq!(t.fingerprint()?, baseline);
        assert!(trial.plan(&t, 1).is_err());
        t.edit_marker = None;
        t.profile = None;
        assert!(trial.plan(&t, 1).is_err());
        Ok(())
    }
}
