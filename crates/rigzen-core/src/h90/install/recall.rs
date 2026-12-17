//! Two bounded USB Program Changes for a reviewed pair, after both saves.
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
        self.before.require_known_start()?;
        ensure!(
            self.before.working != Some(slot),
            "H90 selection did not change"
        );
        let mut checked =
            self.before
                .check_selection(&self.before.fingerprint()?, &self.after, Some(slot))?;
        checked["feedback"] = match notifications {
            Some((snapshot, data)) => self.after.check_recall_events(slot, snapshot, data)?,
            None => Value::Null,
        };
        Ok(checked)
    }
}

struct Transition<'a> {
    prior: &'a Playlist,
    slot: u8,
    identity: String,
    intent: Value,
}

/// Exactly one transition to a new, unambiguous program. Never reusable.
pub struct RecallPermit<'a>(&'a Transition<'a>);

impl<'a> Transition<'a> {
    fn new(prior: &'a Playlist, slot: u8, rig_id: &str, step: usize) -> Result<Self> {
        ensure!((1..=99).contains(&slot), "H90 role out of range");
        prior.require_alternate(slot)?;
        let from = prior.working.context("missing active H90 slot")?;
        ensure!(
            from != slot,
            "the next H90 role must be a different program"
        );
        let identity = prior.fingerprint()?;
        prior.check_selection(&identity, prior, Some(from))?;
        let intent = json!({"format":"rigzen.h90-role-recall","version":1,"rig_id":rig_id,
            "step":step,"before_sha256":identity,"from_slot":from,"slot":slot,
            "channel":1,"program_change":slot-1,"max_messages":1,"persistent_write":false,
            "automatic_retry":false});
        Ok(Self {
            prior,
            slot,
            identity,
            intent,
        })
    }

    fn before(&self, now: &Playlist) -> Result<()> {
        ensure!(
            self.identity == now.fingerprint()?,
            "H90 working state or playlist changed before recall"
        );
        self.prior
            .check_selection(&self.identity, now, self.prior.working)?;
        Ok(())
    }

    fn after(&self, now: &Playlist) -> Result<Value> {
        self.prior
            .check_selection(&self.identity, now, Some(self.slot))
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
