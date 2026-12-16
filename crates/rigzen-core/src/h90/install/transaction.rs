//! One guarded transition, shared by the in-memory simulator and the
//! dedicated creation permit. The receiver is private to these modules.
use super::{Entry, Plan, Playlist, Staged, packet, receive};
use crate::digest;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

// Each command is consumable once. Keep the decision and the success checks
// in one place. Any failure after submission is indeterminate, never a
// reason to send again, undo the slot, or advance to a second program.
pub(super) trait Receiver {
    fn read(&mut self) -> Result<Playlist>;
    fn record(&mut self, intent: &Value) -> Result<()>;
    fn import_once(&mut self, slot: u8, frame: &[u8]) -> Result<Vec<u8>>;
}

struct Simulation {
    state: Playlist,
    recorded: Option<Value>,
    consumed: bool,
}

impl Simulation {
    fn new(state: &Playlist) -> Self {
        Self {
            state: state.clone(),
            recorded: None,
            consumed: false,
        }
    }
}

impl Receiver for Simulation {
    fn read(&mut self) -> Result<Playlist> {
        Ok(self.state.clone())
    }
    fn record(&mut self, intent: &Value) -> Result<()> {
        ensure!(
            !self.consumed && self.recorded.is_none(),
            "import already attempted"
        );
        self.recorded = Some(intent.clone());
        Ok(())
    }
    fn import_once(&mut self, slot: u8, frame: &[u8]) -> Result<Vec<u8>> {
        let intent = self.recorded.as_ref().context("unrecorded import")?;
        ensure!(
            !self.consumed && intent["slot"] == slot && intent["frame_sha256"] == digest(frame),
            "import differs from the recorded operation"
        );
        self.consumed = true;
        let old = self.state.entries[&slot].clone();
        // Drop archive provenance at the first simulated change.
        self.state.manifest = None;
        receive(&mut self.state, slot, frame, &old)?;
        packet::simulated_response(&self.state.list, slot, &old, &self.state.entries[&slot])
    }
}

impl Plan {
    /// Distinct from plan_id because every real target binding has new IDs.
    pub fn stage_id(&self, staged: &Staged) -> Result<String> {
        self.verify_stage(staged)?;
        Ok(digest(&serde_json::to_vec(&(
            "rigzen.h90-bound-stage-v1",
            &staged.report,
        ))?))
    }

    pub(super) fn only_create(&self) -> Result<u8> {
        ensure!(self.create.len() == 1, "expected exactly one new H90 slot");
        self.create
            .keys()
            .next()
            .copied()
            .context("missing H90 slot")
    }

    /// Check optional captured evidence. This is not a substitute for
    /// comparing the entire saved playlist and a separate recall.
    pub fn check_response(&self, bytes: &[u8], after: &Playlist) -> Result<Value> {
        let slot = self.only_create()?;
        let initial = &self.before.entries[&slot];
        let saved = &after.entries[&slot];
        ensure!(
            self.review["can_stage"] == true
                && self.before.list == after.list
                && initial.blank
                && saved.matches(&self.create[&slot]),
            "inconsistent H90 transition"
        );
        packet::check_response(bytes, &self.before.list, slot, initial, saved)?;
        Ok(
            json!({"slot":slot,"single_change_matches":true,"response_sha256":digest(bytes),
            "device_write_proven":false,"recall_proven":false}),
        )
    }

    /// Run the exact staged request against an in-memory copy of another
    /// complete, matching observation. Never contact the device.
    pub fn simulate_import(
        &self,
        staged: &Staged,
        current: &Playlist,
        stage_id: &str,
    ) -> Result<Value> {
        self.execute(staged, stage_id, &mut Simulation::new(current))
    }

    pub(super) fn intent(
        &self,
        stage: &Staged,
        stage_id: &str,
        slot: u8,
        frame: &[u8],
    ) -> Result<Value> {
        Ok(
            json!({"plan_id":self.review["plan_id"],"stage_id":stage_id,"slot":slot,
            "baseline_sha256":self.before.fingerprint()?,"prior_sha256":digest(&self.before.entries[&slot].raw),
            "frame_sha256":digest(frame),"candidate_sha256":digest(&stage.programs[&slot])}),
        )
    }

    pub(super) fn execute(
        &self,
        staged: &Staged,
        stage_id: &str,
        target: &mut impl Receiver,
    ) -> Result<Value> {
        let slot = self.only_create()?;
        ensure!(
            self.stage_id(staged)? == stage_id,
            "stale H90 staging identifier"
        );
        let new = &staged.programs[&slot];
        let frame = packet::encode(&self.before.list, slot, new)?;
        let current = target.read()?;
        self.ready(
            &current,
            self.review["plan_id"].as_str().context("missing plan ID")?,
        )?;
        let fresh = &current.entries[&slot];
        ensure!(
            fresh.blank
                && current.manifest.is_some()
                && current.edit_marker.is_none()
                && current
                    .working
                    .is_none_or(|active| !current.aliases(slot).contains(&active)
                        && current.checked_working().is_some()),
            "H90 target or working state changed"
        );
        let intent = self.intent(staged, stage_id, slot, &frame)?;
        target.record(&intent)?;
        // A changed directory, alias, working selection or untouched program
        // during journaling prevents even the first submission.
        let recheck = target.read()?;
        ensure!(
            current.fingerprint()? == recheck.fingerprint()?,
            "H90 changed after intent"
        );
        let reply = target.import_once(slot, &frame);
        // Even a lost/invalid reply must not suppress independent readback.
        let observed = target.read();
        let verify = || -> Result<Value> {
            let after = observed.context("post-import playlist unavailable")?;
            let comparison = self.compare_saved(staged, &after)?;
            let response = self.check_response(&reply?, &after)?;
            let Entry { raw, .. } = &after.entries[&slot];
            Ok(
                json!({"format":"rigzen.h90-import-rehearsal","version":1,"offline_only":true,
                "simulated":true,"hardware_ready":false,"transmitted":false,"intent":intent,
                "submission_count":1,"attempts_remaining":0,"saved_sha256":digest(raw),
                "response":response,"saved":comparison,"physical_recall_required":true}),
            )
        };
        verify().context("indeterminate import outcome, inspect state without retrying")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::h90::install::{Policy, tests::programs};

    fn sample(slot: u8) -> (Playlist, Plan, Staged, String) {
        let mut base = Playlist::simulated().unwrap();
        base.manifest = Some(digest(b"archive"));
        let mut defs = programs();
        defs.retain(|s, _| *s == slot);
        let policy = Policy {
            allowed: [slot].into(),
            init_sha256: Some(digest(&base.entries[&slot].raw)),
        };
        let plan = base.plan("source", &defs, &policy).unwrap();
        let stage = plan
            .stage(&base, plan.report()["plan_id"].as_str().unwrap())
            .unwrap();
        let id = plan.stage_id(&stage).unwrap();
        (base, plan, stage, id)
    }

    #[test]
    fn reviewed_identity_is_per_stage_and_a_receiver_never_retries() -> Result<()> {
        for slot in [1, 99] {
            let (base, plan, stage, id) = sample(slot);
            let next = plan.stage(&base, plan.report()["plan_id"].as_str().unwrap())?;
            assert_ne!(plan.stage_id(&next)?, id);
            let mut device = Simulation::new(&base);
            assert!(plan.execute(&next, &id, &mut device).is_err());
            assert!(device.recorded.is_none() && !device.consumed);
            let pass = plan.execute(&stage, &id, &mut device)?;
            assert_eq!(pass["response"]["slot"], slot);
            assert_eq!(pass["saved"]["other_slots_unchanged"], 98);
            assert_eq!(pass["transmitted"], false);
            assert!(device.consumed);
            assert!(plan.execute(&stage, &id, &mut device).is_err());
            let old = &base.entries[&slot];
            let new = &device.state.entries[&slot];
            let packet =
                |name: &str, n: u8, old: &Entry| packet::simulated_response(name, n, old, new);
            for wrong in [
                packet("other", slot, old)?,
                packet(&base.list, 100 - slot, old)?,
                packet(&base.list, slot, new)?,
                [
                    packet(&base.list, slot, old)?,
                    packet(&base.list, slot, old)?,
                ]
                .concat(),
            ] {
                assert!(plan.check_response(&wrong, &device.state).is_err());
            }
        }
        Ok(())
    }

    struct Interrupt<'a> {
        inner: Simulation,
        fault: &'a str,
        reads: u8,
        sends: u8,
    }
    impl Receiver for Interrupt<'_> {
        fn read(&mut self) -> Result<Playlist> {
            self.reads += 1;
            ensure!(
                !(self.reads == 3 && self.fault == "no_readback"),
                "read error"
            );
            let mut state = self.inner.read()?;
            match (self.reads, self.fault) {
                (1, "changed") | (2, "race") | (3, "working") => {
                    state.working_sha256 = digest(b"changed")
                }
                (3, "unrelated") => {
                    state.entries.insert(2, state.entries[&1].clone());
                }
                (3, "unsaved") => {
                    state.entries.insert(1, state.entries[&2].clone());
                }
                _ => {}
            }
            Ok(state)
        }
        fn record(&mut self, intent: &Value) -> Result<()> {
            ensure!(self.fault != "journal", "cannot record intent");
            self.inner.record(intent)
        }
        fn import_once(&mut self, slot: u8, frame: &[u8]) -> Result<Vec<u8>> {
            self.sends += 1;
            let mut reply = self.inner.import_once(slot, frame)?;
            ensure!(self.fault != "lost", "timeout after import");
            if self.fault == "crc" {
                reply[5] ^= 1;
            }
            Ok(reply)
        }
    }

    #[test]
    fn stale_preflight_sends_nothing_and_ambiguous_submission_always_reads_back_once() {
        let (base, plan, stage, id) = sample(1);
        for fault in [
            "changed",
            "race",
            "journal",
            "lost",
            "crc",
            "unrelated",
            "working",
            "no_readback",
            "unsaved",
        ] {
            let mut device = Interrupt {
                inner: Simulation::new(&base),
                fault,
                reads: 0,
                sends: 0,
            };
            let err = plan.execute(&stage, &id, &mut device).unwrap_err();
            if matches!(fault, "changed" | "race" | "journal") {
                assert_eq!(device.sends, 0, "{fault}");
                assert!(!device.inner.consumed);
            } else {
                assert_eq!((device.sends, device.reads), (1, 3), "{fault}");
                assert!(err.to_string().contains("without retrying"), "{fault}");
            }
        }
    }
}
