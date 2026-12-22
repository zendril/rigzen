//! Single-use USB Program Changes for a reviewed pair or a source-bound selection.
//! Only the installation engine can mint these permits. There is no raw MIDI
//! argument or way to skip the fresh working and saved playlist checks.
use super::{CaptureStep, PairReceipt, Playlist};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
mod library;
pub use library::ClosedLibraryReturn;
mod scene;

/// The supported installation profile uses channel one, PC zero for slot one.
/// This type can only be constructed after recording and rechecking the intent.
pub struct ProgramChange(u8);
impl ProgramChange {
    pub fn into_bytes(self) -> [u8; 2] {
        [0xc0, self.0 - 1]
    }
}

pub trait RecallTransport {
    fn observe(&mut self, step: CaptureStep) -> Result<Playlist>;
    fn journal(&mut self, intent: &Value) -> Result<()>;
    fn select(&mut self, change: ProgramChange) -> Result<()>;
}

#[cfg_attr(test, derive(Clone))]
pub struct RecallObservation {
    pub before: Playlist,
    pub intent: Vec<u8>,
    pub after: Playlist,
}

impl RecallObservation {
    /// Reconstruct a role receipt from independent target archives and any
    /// intervening notifications. The reviewed transition checks the intent
    /// and the exact predecessor again before advancing the installation.
    pub fn selection_receipt(
        &self,
        slot: u8,
        notifications: Option<(&[u8], &[u8])>,
    ) -> Result<Value> {
        let intent: Value = serde_json::from_slice(&self.intent)?;
        if intent["format"] == scene::FORMAT {
            return self.scene_receipt(slot, &intent, notifications);
        }
        let mut checked = if intent["format"] == "rigzen.h90-library-selection" {
            self.library_receipt(slot, &intent)?
        } else if self.before.working == Some(slot) {
            Selection::reload_matching(&self.before, slot)?
                .transition
                .verify(self)?
        } else if self.before.active_trial().is_some() || self.after.active_trial().is_some() {
            // Replay just this receipt, without releasing a permit. Rebuild
            // all intent fields except the source digest, which the caller
            // independently binds to its reviewed draft and first journal.
            let returning = self.before.active_trial().is_some();
            let entry = self
                .before
                .entries
                .get(&slot)
                .context("missing H90 trial position")?;
            let source = if returning {
                super::Definition::read(&entry.raw)?
            } else {
                super::Definition::reference(&entry.raw, entry.codes)?
            };
            let intent: Value = serde_json::from_slice(&self.intent)?;
            let digest = intent["source_sha256"]
                .as_str()
                .context("missing H90 trial source")?;
            let selection = Selection::trial(&self.before, slot, &source, digest, returning)?;
            selection.transition.verify(self)?
        } else {
            self.before.require_known_start()?;
            ensure!(
                self.before.working != Some(slot),
                "H90 selection did not change"
            );
            self.before
                .check_selection(&self.before.fingerprint()?, &self.after, Some(slot))?
        };
        checked["feedback"] = match notifications {
            Some((snapshot, data))
                if intent["format"] == "rigzen.h90-library-selection"
                    && intent["library_trial"] == "recall" =>
            {
                self.after.check_library_events(slot, snapshot, data)?
            }
            Some((snapshot, data)) => self.after.check_recall_events(slot, snapshot, data)?,
            None => Value::Null,
        };
        Ok(checked)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TrialStep {
    Library,
    SavedEdit,
    LibraryReturn,
    ReviewedReturn,
    Recall,
    Return,
    ReloadMatching,
}

struct Transition<'a> {
    prior: &'a Playlist,
    slot: u8,
    identity: String,
    intent: Value,
    trial: Option<TrialStep>,
    scene: Option<scene::Proof>,
}

/// Exactly one transition to an unambiguous program. Never reusable.
pub struct RecallPermit<'a>(&'a Transition<'a>);

impl<'a> Transition<'a> {
    fn new(prior: &'a Playlist, slot: u8, rig_id: &str, step: usize) -> Result<Self> {
        ensure!((1..=99).contains(&slot), "H90 role out of range");
        prior.require_alternate(slot)?;
        Self::checked(prior, slot, rig_id, step, None)
    }

    // Each caller has checked an ordinary destination or an exact
    // separately reviewed trial. No arbitrary position can reach a permit.
    fn checked(
        prior: &'a Playlist,
        slot: u8,
        rig_id: &str,
        step: usize,
        trial: Option<TrialStep>,
    ) -> Result<Self> {
        let from = prior.working.context("missing active H90 slot")?;
        ensure!(
            (from == slot) == (trial == Some(TrialStep::ReloadMatching)),
            "only a separately reviewed H90 reload may target the same program"
        );
        let identity = prior.fingerprint()?;
        let intent = json!({"format":"rigzen.h90-role-recall","version":1,"rig_id":rig_id,
            "step":step,"before_sha256":identity,"from_slot":from,"slot":slot,
            "channel":1,"program_change":slot-1,"max_messages":1,"persistent_write":false,
            "automatic_retry":false});
        let transition = Self {
            prior,
            slot,
            identity,
            intent,
            trial,
            scene: None,
        };
        transition.before(prior)?;
        Ok(transition)
    }

    fn before(&self, now: &Playlist) -> Result<()> {
        ensure!(
            self.identity == now.fingerprint()?,
            "H90 working state or playlist changed before recall"
        );
        let from = self.prior.working.context("missing active H90 slot")?;
        if self.scene.as_ref().is_some_and(|s| s.origin) {
            self.prior.check_scene_reference(now, from)?;
            return Ok(());
        }
        if self.trial == Some(TrialStep::ReloadMatching) {
            return matching_marked(now, self.slot);
        }
        if self.trial == Some(TrialStep::LibraryReturn) {
            self.prior.library_observation(now, from)?;
            return Ok(());
        }
        // A verified reversal, interrupted pre-delay exercise or proven
        // new save must still match the exact state bound into its review.
        if matches!(
            self.trial,
            Some(TrialStep::ReviewedReturn | TrialStep::SavedEdit)
        ) {
            ensure!(
                now.working == Some(from)
                    && now.aliases(from) == [from]
                    && now.entries == self.prior.entries
                    && now.edit_marker == self.prior.edit_marker
                    && matches!(now.edit_marker, None | Some(1)),
                "H90 reviewed working state changed"
            );
            return Ok(());
        }
        let expected_trial = (self.trial == Some(TrialStep::Return)).then_some(from);
        self.prior
            .check_selection_for(&self.identity, now, Some(from), expected_trial)?;
        Ok(())
    }

    fn after(&self, now: &Playlist) -> Result<Value> {
        if self.intent["discard_interrupted_position"] == true
            || self.intent["return_after_incomplete_feedback"] == true
        {
            ensure!(
                self.trial
                    == Some(if self.intent["return_after_incomplete_feedback"] == true {
                        TrialStep::LibraryReturn
                    } else {
                        TrialStep::ReviewedReturn
                    })
                    && now.edit_marker.is_none()
                    && self.intent["library_save"]["clean_return_sha256"] == now.fingerprint()?,
                "H90 return differs from the original clean program or playlist"
            );
        }
        if let Some(expected) = self.scene_target() {
            ensure!(
                now.fingerprint()? == expected,
                "recalled H90 program differs from the clean scene reference"
            );
            return self.prior.check_scene_reference(now, self.slot);
        }
        if matches!(self.trial, Some(TrialStep::Library | TrialStep::SavedEdit)) {
            return self.prior.library_observation(now, self.slot);
        }
        let expected_trial = (self.trial == Some(TrialStep::Recall)).then_some(self.slot);
        self.prior
            .check_selection_for(&self.identity, now, Some(self.slot), expected_trial)
    }

    fn check_intent(&self, log: &RecallObservation) -> Result<()> {
        self.before(&log.before)?;
        ensure!(
            log.intent == serde_json::to_vec_pretty(&self.intent)?,
            "H90 recall intent changed"
        );
        Ok(())
    }

    fn verify(&self, log: &RecallObservation) -> Result<Value> {
        self.check_intent(log)?;
        self.after(&log.after)
    }
}

impl RecallPermit<'_> {
    /// Only this reviewed transition uses the library identity check
    /// when comparing post-selection notifications.
    pub fn library_recall(&self) -> bool {
        self.0.scene_target().is_some()
            || matches!(
                self.0.trial,
                Some(TrialStep::Library | TrialStep::SavedEdit)
            )
    }

    pub fn deliver(self, session: &mut impl RecallTransport) -> Result<Value> {
        self.0.before(&session.observe(CaptureStep::Before)?)?;
        session.journal(&self.0.intent)?;
        self.0.before(&session.observe(CaptureStep::Check)?)?;
        session.select(ProgramChange(self.0.slot))?;
        self.0.after(&session.observe(CaptureStep::After)?)
    }
}

// A marker can represent unsaved state outside the decoded fields. A reload
// needs explicit discard consent even when all comparable settings agree.
fn matching_marked(prior: &Playlist, slot: u8) -> Result<()> {
    prior.require_alternate(slot)?;
    ensure!(
        prior.working == Some(slot)
            && prior.edit_marker == Some(1)
            && prior.checked_working().is_some()
            && prior.entries.len() == 99,
        "reload requires a marked active H90 program with all supported settings matching the unique save"
    );
    Ok(())
}

/// An exact match to a unique saved program. Selection never imports a
/// program or accepts arbitrary MIDI.
pub struct Selection<'a> {
    transition: Transition<'a>,
    preview: Value,
}

impl<'a> Selection<'a> {
    /// Review discarding the edit marker on the exact active program only.
    /// Do not use this to recover from a failed recall or an active trial.
    pub fn reload_matching(prior: &'a Playlist, slot: u8) -> Result<Self> {
        matching_marked(prior, slot)?;
        let entry = &prior.entries[&slot];
        let source = super::Definition::read(&entry.raw)?;
        Self::checked(
            prior,
            slot,
            &source,
            &crate::digest(&entry.raw),
            Some(TrialStep::ReloadMatching),
        )
    }

    pub(crate) fn new(
        prior: &'a Playlist,
        slot: u8,
        source: &super::Definition,
        source_digest: &str,
    ) -> Result<Self> {
        prior.require_known_start()?;
        prior.require_alternate(slot)?;
        let entry = &prior.entries[&slot];
        let def = super::Definition::read(&entry.raw)?;
        ensure!(
            source == &def,
            "H90 saved program differs from the supplied source"
        );
        Self::checked(prior, slot, source, source_digest, None)
    }

    pub(super) fn trial(
        prior: &'a Playlist,
        slot: u8,
        source: &super::Definition,
        source_digest: &str,
        returning: bool,
    ) -> Result<Self> {
        let entry = prior
            .entries
            .get(&slot)
            .context("missing H90 trial position")?;
        ensure!(
            !entry.blank && prior.aliases(slot) == [slot] && entry.matches(source),
            "H90 trial requires a unique, exactly matching saved program"
        );
        let role = if returning {
            prior.require_alternate(slot)?;
            TrialStep::Return
        } else {
            prior.require_known_start()?;
            ensure!(
                crate::h90::models::BOOK.series_trial(entry.codes).is_some(),
                "not a trial pair"
            );
            ensure!(
                super::builder::build_with(source, &entry.ids)?.as_slice() == &*entry.raw,
                "H90 trial native settings differ from the exact reviewed program"
            );
            TrialStep::Recall
        };
        Self::checked(prior, slot, source, source_digest, Some(role))
    }

    fn checked(
        prior: &'a Playlist,
        slot: u8,
        source: &super::Definition,
        source_digest: &str,
        trial: Option<TrialStep>,
    ) -> Result<Self> {
        let entry = &prior.entries[&slot];
        let controls =
            crate::h90::comparison::recall_fields(&crate::h90::parse_native(&entry.raw)?)
                .context("unsupported H90 recall layout")?
                .iter()
                .map(|(_, fields)| fields.len())
                .sum::<usize>();
        let mut preview = json!({"format":"rigzen.h90-selection","version":1,
            "before_sha256":prior.fingerprint()?,"source_sha256":source_digest,
            "saved_sha256":crate::digest(&entry.raw),"from_slot":prior.working,"slot":slot,
            "name":entry.name,"dependencies":source.dependencies(),"routing":source.routing,
            "channel":1,"program_change":slot-1,"max_messages":1,"working_controls_expected":controls,
            "saved_programs_to_preserve":prior.entries.len(),"saved_settings_match":true,
            "persistent_write":false,"automatic_retry":false,"automatic_return":false});
        if let Some(operation) = trial {
            preview
                .as_object_mut()
                .context("invalid H90 recall preview")?
                .remove("name");
            match operation {
                TrialStep::Library
                | TrialStep::SavedEdit
                | TrialStep::LibraryReturn
                | TrialStep::ReviewedReturn => {
                    anyhow::bail!("use a library draft")
                }
                TrialStep::Recall => preview["pair_trial"] = "recall_trial".into(),
                TrialStep::Return => preview["pair_trial"] = "return_to_original".into(),
                TrialStep::ReloadMatching => {
                    preview["format"] = "rigzen.h90-reload-matching".into();
                    preview["discard_unreported_edits"] = true.into();
                    preview["edit_marker"] = 1.into();
                }
            }
        }
        let id = crate::digest(&serde_json::to_vec(&preview)?);
        let mut transition = Transition::checked(prior, slot, &id, 1, trial)?;
        preview["selection_id"] = id.into();
        // A standalone selection can never fill a missing paired role.
        transition.intent = preview.clone();
        Ok(Self {
            transition,
            preview,
        })
    }

    pub fn preview(&self) -> &Value {
        &self.preview
    }

    pub fn deliver(
        self,
        id: &str,
        muted: bool,
        clean: bool,
        isolated_map: bool,
        send: impl FnOnce(RecallPermit<'_>) -> Result<Value>,
    ) -> Result<Value> {
        ensure!(
            !matches!(
                self.transition.trial,
                Some(TrialStep::ReloadMatching | TrialStep::SavedEdit)
            ) && self.preview["discard_interrupted_pre_delay"] != true
                && self.preview["discard_interrupted_position"] != true
                && self.preview["return_after_incomplete_feedback"] != true,
            "leaving a marked H90 edit requires separate approval"
        );
        ensure!(
            muted && clean && isolated_map,
            "confirm muted monitoring, no unsaved edits and isolated linear channel 1 mapping"
        );
        ensure!(
            self.preview["selection_id"] == id,
            "stale H90 selection review"
        );
        let result = send(RecallPermit(&self.transition))?;
        if self.transition.scene.is_some() {
            scene::require_pair(&result)?;
        }
        Ok(result)
    }

    /// A missing working notification can only support this one clean
    /// departure after explicit review. Never retry the outward selection.
    pub fn return_after_incomplete_feedback(
        self,
        id: &str,
        muted: bool,
        clean: bool,
        isolated_map: bool,
        send: impl FnOnce(RecallPermit<'_>) -> Result<Value>,
    ) -> Result<Value> {
        ensure!(
            self.transition.trial == Some(TrialStep::LibraryReturn)
                && self.preview["return_after_incomplete_feedback"] == true
                && self.preview["outward_feedback_verified"] == false
                && self.preview["selection_id"] == id
                && muted
                && clean
                && isolated_map,
            "review the H90 feedback failure and confirm clean, isolated and muted monitoring"
        );
        send(RecallPermit(&self.transition))
    }

    /// No other marked working state may use this departure. The review
    /// is bound to a clean outward selection and the exact failed exercise.
    pub fn discard_interrupted_pre_delay(
        self,
        id: &str,
        muted: bool,
        isolated_map: bool,
        send: impl FnOnce(RecallPermit<'_>) -> Result<Value>,
    ) -> Result<Value> {
        ensure!(
            self.transition.trial == Some(TrialStep::ReviewedReturn)
                && self.preview["discard_interrupted_pre_delay"] == true
                && self.preview["selection_id"] == id
                && muted
                && isolated_map,
            "expected the isolated, muted and independently verified H90 pre-delay return"
        );
        send(RecallPermit(&self.transition))
    }

    /// Only a stopped unsynced timing position trial can request this
    /// departure. No retry, ordinary selection or pre-delay consent applies.
    pub fn discard_interrupted_position(
        self,
        id: &str,
        muted: bool,
        isolated_map: bool,
        send: impl FnOnce(RecallPermit<'_>) -> Result<Value>,
    ) -> Result<Value> {
        ensure!(
            self.transition.trial == Some(TrialStep::ReviewedReturn)
                && self.preview["discard_interrupted_position"] == true
                && self.preview["working_restored"] == false
                && self.preview["selection_id"] == id
                && muted
                && isolated_map,
            "expected the isolated, muted and independently verified H90 position discard"
        );
        send(RecallPermit(&self.transition))
    }

    pub fn leave_saved_edit(
        self,
        id: &str,
        muted: bool,
        leave_saved_edit: bool,
        isolated_map: bool,
        send: impl FnOnce(RecallPermit<'_>) -> Result<Value>,
    ) -> Result<Value> {
        ensure!(
            self.transition.trial == Some(TrialStep::SavedEdit)
                && self.preview["selection_id"] == id
                && muted
                && leave_saved_edit
                && isolated_map,
            "confirm departure from the exact saved H90 edit, muted monitoring and isolated mapping"
        );
        send(RecallPermit(&self.transition))
    }

    pub fn reload(
        self,
        id: &str,
        muted: bool,
        discard_unreported_edits: bool,
        isolated_map: bool,
        send: impl FnOnce(RecallPermit<'_>) -> Result<Value>,
    ) -> Result<Value> {
        ensure!(
            self.transition.trial == Some(TrialStep::ReloadMatching)
                && self.preview["selection_id"] == id
                && muted
                && discard_unreported_edits
                && isolated_map,
            "confirm discard of unreported edits, muted monitoring and isolated mapping for this exact H90 reload"
        );
        send(RecallPermit(&self.transition))
    }

    pub fn verify(&self, log: &RecallObservation) -> Result<Value> {
        ensure!(
            self.transition.scene.is_none(),
            "H90 scene reference verification requires its recorded notification pair"
        );
        self.verify_log(log)
    }

    fn verify_log(&self, log: &RecallObservation) -> Result<Value> {
        let mut result = self.transition.verify(log)?;
        if matches!(
            self.transition.trial,
            Some(TrialStep::Library | TrialStep::SavedEdit)
        ) {
            result["working"] = log
                .after
                .library_working
                .clone()
                .context("missing H90 library observation")?;
        } else if !matches!(
            self.transition.trial,
            Some(TrialStep::LibraryReturn | TrialStep::ReviewedReturn)
        ) {
            ensure!(
                result["working_controls_matched"] == self.preview["working_controls_expected"],
                "incomplete working control comparison"
            );
        }
        result["selection_id"] = self.preview["selection_id"].clone();
        if self.preview["return_after_incomplete_feedback"] == true {
            result["return_after_incomplete_feedback"] = true.into();
            result["outward_feedback_verified"] = false.into();
            result["outward_recall_verified"] = false.into();
            result["outward_feedback_failure"] = self.preview["outward_feedback_failure"].clone();
            result["clean_return_verified"] = true.into();
            result["return_only"] = true.into();
            result["working_edits_allowed"] = false.into();
        }
        if self.preview["discard_interrupted_position"] == true {
            result["discard_interrupted_position"] = true.into();
            result["working_restored"] = false.into();
            result["exercise_verified"] = false.into();
            result["clean_return_verified"] = true.into();
        }
        result["source_sha256"] = self.preview["source_sha256"].clone();
        result["persistent_write"] = false.into();
        Ok(result)
    }
}

impl PairReceipt {
    /// Inspect an unresolved intent using a separate observation. This returns
    /// facts about the later state only, never a receipt or a live permit.
    pub(crate) fn inspect_recall(
        &self,
        rig_id: &str,
        previous: Option<&RecallObservation>,
        pending: &RecallObservation,
    ) -> Result<Value> {
        ensure!(
            self.report()["offline_only"] == true && self.report()["historical_stages"] == false,
            "expected a replay of both ordered imports"
        );
        let (before, index) = if let Some(log) = previous {
            Transition::new(&self.saved, self.order[0], rig_id, 1)?.verify(log)?;
            (&log.after, 1)
        } else {
            (&self.saved, 0)
        };
        let request = Transition::new(before, self.order[index], rig_id, index + 1)?;
        request.check_intent(pending)?;
        // Absence of an after-archive does not mean the change was lost.
        // Establish the actual slot, including a different valid selection.
        let active = before.check_selection(&request.identity, &pending.after, None)?;
        let outcome = if pending.after.working == Some(request.slot) {
            "requested_program_observed"
        } else if pending.after.working == before.working {
            "previous_program_observed"
        } else {
            "different_program_observed"
        };
        Ok(json!({
            "format":"rigzen.interrupted-recall","version":1,"rig_id":rig_id,
            "pair_id":self.report()["pair_id"],"source_sha256":self.report()["source_sha256"],
            "both_saved_checked":true,"other_slots_unchanged":self.report()["saved"]["other_slots_unchanged"],
            "verified_preceding_recalls":index,"role":if index==0 {"on_preset_load"} else {"manual"},
            "requested_slot":request.slot,"prior_slot":before.working,"observed":active,"outcome":outcome,
            "delivery_proven":false,"recall_cause_verified":false,"session_complete":false,
            "original_readback_missing":true,"offline_only":true,"resume_allowed":false,
            "retry_allowed":false,"device_write_allowed":false,"hardware_acceptance_passed":false
        }))
    }

    pub(crate) fn check_recalls(
        self,
        rig_id: &str,
        execute: bool,
        mut step: impl FnMut(u8, Option<RecallPermit<'_>>) -> Result<RecallObservation>,
    ) -> Result<Self> {
        ensure!(
            self.report()["historical_stages"] == false
                && self.report()["offline_only"] == !execute,
            "a pair audit cannot release live recall permits"
        );
        let mut check = |prior: &Playlist, index: usize| -> Result<Playlist> {
            let slot = self.order[index];
            let transition = Transition::new(prior, slot, rig_id, index + 1)?;
            let log = step(slot, execute.then_some(RecallPermit(&transition)))?;
            transition.verify(&log)?;
            Ok(log.after)
        };
        let load = check(&self.saved, 0)?;
        let manual = check(&load, 1)?;
        self.with_recalls(&load, &manual)
    }
}

#[cfg(test)]
mod reload_tests {
    use super::super::device::tests::guarded_target;
    use super::*;

    #[test]
    fn only_a_marked_match_can_request_a_reload_and_never_an_ordinary_selection() -> Result<()> {
        let mut marked = guarded_target()?;
        assert!(Selection::reload_matching(&marked, 99).is_err());
        marked.edit_marker = Some(1);
        assert!(marked.require_known_start().is_err());
        assert!(Selection::reload_matching(&marked, 98).is_err());
        let review = || Selection::reload_matching(&marked, 99);
        let request = review()?;
        let id = request.preview()["selection_id"].as_str().unwrap();
        assert_eq!(request.preview()["discard_unreported_edits"], true);
        assert!(
            review()?
                .deliver(id, true, true, true, |_| panic!())
                .is_err()
        );
        assert!(
            review()?
                .reload(id, true, false, true, |_| panic!())
                .is_err()
        );
        assert!(
            review()?
                .reload("stale", true, true, true, |_| panic!())
                .is_err()
        );
        for i in 0..6 {
            let mut changed = marked.clone();
            match i {
                0 => changed.edit_marker = Some(0),
                1 => changed.working_controls = None,
                2 => changed.working_performance = None,
                3 => changed.working = Some(1),
                4 => {
                    changed.entries.insert(17, marked.entries[&99].clone());
                }
                _ => {
                    changed.entries.remove(&1);
                }
            }
            assert!(Selection::reload_matching(&changed, 99).is_err());
        }
        Ok(())
    }

    struct Pedal {
        before: Playlist,
        check: Playlist,
        after: Playlist,
        sent: Vec<[u8; 2]>,
        intent: Vec<u8>,
    }
    impl RecallTransport for Pedal {
        fn observe(&mut self, step: CaptureStep) -> Result<Playlist> {
            Ok(match step {
                CaptureStep::Before => self.before.clone(),
                CaptureStep::Check => self.check.clone(),
                CaptureStep::After => self.after.clone(),
            })
        }
        fn journal(&mut self, intent: &Value) -> Result<()> {
            assert!(self.sent.is_empty() && self.intent.is_empty());
            self.intent = serde_json::to_vec_pretty(intent)?;
            Ok(())
        }
        fn select(&mut self, change: ProgramChange) -> Result<()> {
            assert!(!self.intent.is_empty());
            self.sent.push(change.into_bytes());
            Ok(())
        }
    }
    #[test]
    fn reload_rechecks_all_slots_and_requires_clean_readback_before_replay() -> Result<()> {
        let after = guarded_target()?;
        let mut marked = after.clone();
        marked.working_sha256 = crate::digest(b"marked");
        marked.edit_marker = Some(1);
        let review = || Selection::reload_matching(&marked, 99);
        let request = review()?;
        let id = request.preview()["selection_id"].as_str().unwrap();
        for i in 0..5 {
            let mut pedal = Pedal {
                before: marked.clone(),
                check: marked.clone(),
                after: after.clone(),
                sent: vec![],
                intent: vec![],
            };
            match i {
                0 => pedal.check.working_sha256 = crate::digest(b"changed"),
                1 => pedal.check.edit_marker = None,
                2 => pedal.after.edit_marker = Some(1),
                3 => {
                    pedal.after.entries.remove(&10);
                }
                _ => {}
            }
            let result =
                review()?.reload(id, true, true, true, |permit| permit.deliver(&mut pedal));
            if i < 2 {
                assert!(pedal.sent.is_empty());
            } else {
                assert_eq!(pedal.sent, [[0xc0, 98]]);
            }
            if i < 4 {
                assert!(result.is_err());
                continue;
            }
            let mut log = RecallObservation {
                before: pedal.before,
                intent: pedal.intent,
                after: pedal.after,
            };
            let mut expected = result?;
            expected["feedback"] = Value::Null;
            assert_eq!(log.selection_receipt(99, None)?, expected);
            assert_eq!(request.verify(&log)?["saved_positions_compared"], 99);
            log.intent.push(b' ');
            assert!(log.selection_receipt(99, None).is_err());
        }
        Ok(())
    }
}
