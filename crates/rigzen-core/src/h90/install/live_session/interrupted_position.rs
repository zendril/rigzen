//! This consumes a checked session. A stopped timing exercise can only
//! support a separately reviewed discard on return. No revision, save or
//! permission to start a new audition results from this inspection.
use super::*;
use crate::h90::profile::{LIVE, ProbeKind};

impl LiveSession {
    pub fn interrupted_position_return(
        self,
        review: &[u8],
        delivery: &[u8],
        [events, snapshot, repeat]: [&[u8]; 3],
        [reverse, stopped]: [&[u8]; 2],
        first: WorkingObservation,
        second: WorkingObservation,
    ) -> Result<(Value, RestoredLibrary)> {
        ensure!(
            delivery == br#"{"delivery":"unknown","automatic_retry":false}"#,
            "missing original H90 position delivery marker"
        );
        ensure!(
            !self.restore_only
                && self.manual.is_empty()
                && self.pending_position.is_none()
                && self.home != self.current.slot
                && self.current.inventory.entries.len() == 99
                && self.current.inventory.manifest.is_some(),
            "expected the reviewed H90 program without outstanding edits"
        );
        wire_live::same(&self.baseline, &self.current.working_data)?;
        crate::check_size(review)?;
        let recorded: Value = serde_json::from_slice(review)?;
        let request: LiveRequest = serde_json::from_value(recorded["request"].clone())?;
        ensure!(
            matches!(&request, LiveRequest::ExercisePositions { changes } if changes.len() == 1),
            "expected one stopped H90 position exercise"
        );
        let mut plan = self.replay_plan(&request, review)?;
        let [forward, back] = plan.steps.as_slice() else {
            anyhow::bail!("expected exactly two H90 position steps")
        };
        let address = forward.address;
        let trial = self
            .trials
            .iter()
            .find(|t| t.target.address == address)
            .context("missing H90 position trial")?;
        let t = &trial.target;
        ensure!(
            trial.standalone
                && LIVE
                    .position_rule(&t.algorithm, address[2], &t.control)
                    .is_some_and(|rule| rule.probe == ProbeKind::Time && rule.replay_only)
                && !forward.reverse
                && forward.repeat
                && back.reverse
                && !back.repeat
                && address == back.address
                && plan.steps.iter().all(|s| s.request.is_none())
                && snapshot == repeat,
            "expected an isolated, replay-only H90 timing position and exact forward repeat"
        );
        plan.observe(events, snapshot, Some(repeat))?;
        ensure!(
            plan.verified == 1
                && plan.evidence[0]["verified"] == true
                && plan.review.get("probe_difference").is_none(),
            "H90 forward position differs from the approved movement"
        );
        let (list, data) = working_bodies(stopped)?;
        ensure!(
            list == self.current.list_body,
            "H90 playlist changed during position exercise"
        );
        let (_, returned) = wire_live::position_change(&plan.last, &data, address)?;
        wire_live::position_feedback(reverse, &data, &returned)?;
        wire_live::stopped_timing_scalar(&self.baseline, &data, address)?;
        let frame = stopped
            .split_inclusive(|b| *b == 0xf7)
            .nth(1)
            .context("missing stopped H90 working frame")?;
        let frame_digest = digest(frame);
        self.current.same_target(&first)?;
        first.same_target(&second)?;
        let fingerprint = first.inventory.fingerprint()?;
        ensure!(
            fingerprint == second.inventory.fingerprint()?,
            "H90 independent archives differ"
        );
        for read in [&first, &second] {
            ensure!(
                read.working_data == data
                    && read.inventory.working_sha256 == frame_digest
                    && read.inventory.manifest.is_some()
                    && read.inventory.entries.len() == 99
                    && read.inventory.edit_marker == Some(1)
                    && read.working.edit_marker == Some(1),
                "missing or changed independent H90 timing exercise read"
            );
        }
        let report = json!({
            "format":"rigzen.h90.interrupted-position","version":1,
            "selection_id":self.selection,"revision_id":self.chain,"edit_id":plan.review["edit_id"],
            "algorithm":t.algorithm,"control":t.control,"side":t.side,
            "exercise_verified":false,"working_restored":false,
            "position_and_display_restored":true,"scalar_difference_f32_steps":1,
            "discard_on_return_only":true,"return_slot":self.home,
            "changed_properties":[0],"steps_observed":2,"saved_programs_unchanged":99,
            "forward_events_sha256":digest(events),"forward_snapshot_sha256":digest(snapshot),
            "repeat_sha256":digest(repeat),"reverse_events_sha256":digest(reverse),
            "reverse_snapshot_sha256":digest(stopped),
            "first_sha256":fingerprint,"second_sha256":second.inventory.fingerprint()?
        });
        let proof = RestoredLibrary {
            playlist: second.inventory,
            selection_id: self.selection,
            evidence: ReturnEvidence::InterruptedPosition(digest(&serde_json::to_vec(&report)?)),
        };
        Ok((report, proof))
    }
}
