//! Single-use USB Program Changes for a reviewed pair or a source-bound selection.
//! Only the installation engine can mint these permits. There is no raw MIDI
//! argument or way to skip the fresh working and saved playlist checks.
use super::{CaptureStep, PairReceipt, Playlist};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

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
        let mut checked =
            if self.before.active_trial().is_some() || self.after.active_trial().is_some() {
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
            Some((snapshot, data)) => self.after.check_recall_events(slot, snapshot, data)?,
            None => Value::Null,
        };
        Ok(checked)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TrialStep {
    Recall,
    Return,
}

struct Transition<'a> {
    prior: &'a Playlist,
    slot: u8,
    identity: String,
    intent: Value,
    trial: Option<TrialStep>,
}

/// Exactly one transition to a new, unambiguous program. Never reusable.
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
            from != slot,
            "the next H90 role must be a different program"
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
        let expected_trial = (self.trial == Some(TrialStep::Return)).then_some(from);
        self.prior
            .check_selection_for(&self.identity, now, Some(from), expected_trial)?;
        Ok(())
    }

    fn after(&self, now: &Playlist) -> Result<Value> {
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
    pub fn deliver(self, session: &mut impl RecallTransport) -> Result<Value> {
        self.0.before(&session.observe(CaptureStep::Before)?)?;
        session.journal(&self.0.intent)?;
        self.0.before(&session.observe(CaptureStep::Check)?)?;
        session.select(ProgramChange(self.0.slot))?;
        self.0.after(&session.observe(CaptureStep::After)?)
    }
}

/// An exact match between a standalone source and an inactive, unique saved
/// program. Selection never imports a program or accepts arbitrary MIDI.
pub struct Selection<'a> {
    transition: Transition<'a>,
    preview: Value,
}

impl<'a> Selection<'a> {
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
            preview["pair_trial"] = match operation {
                TrialStep::Recall => "recall_trial",
                TrialStep::Return => "return_to_original",
            }
            .into();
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
            muted && clean && isolated_map,
            "confirm muted monitoring, no unsaved edits and isolated linear channel 1 mapping"
        );
        ensure!(
            self.preview["selection_id"] == id,
            "stale H90 selection review"
        );
        send(RecallPermit(&self.transition))
    }

    pub fn verify(&self, log: &RecallObservation) -> Result<Value> {
        let mut result = self.transition.verify(log)?;
        ensure!(
            result["working_controls_matched"] == self.preview["working_controls_expected"],
            "incomplete working control comparison"
        );
        result["selection_id"] = self.preview["selection_id"].clone();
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
