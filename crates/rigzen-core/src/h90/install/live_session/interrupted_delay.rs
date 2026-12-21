//! Replay of one stopped pre-delay exercise. The clean session is consumed.
//! No parameter write, ordinary revision or saved tone can result.
use super::*;

impl LiveSession {
    pub fn interrupted_pre_delay_return(
        mut self,
        review: &[u8],
        events: &[u8],
        snapshot: &[u8],
        repeat: &[u8],
        first: WorkingObservation,
        second: WorkingObservation,
    ) -> Result<(Value, RestoredLibrary)> {
        let address = [1, 6, 5];
        ensure!(
            !self.restore_only
                && self.manual.is_empty()
                && self.chain == self.selection
                && self.baseline == self.current.working_data
                && self.current.working.edit_marker.is_none()
                && self.current.inventory.edit_marker.is_none()
                && self.home != self.current.slot
                && self.read_only.iter().any(|v| {
                    v["address"] == json!(address)
                        && v["algorithm"] == "SP2016 Reverb"
                        && v["control"] == "Pre Delay"
                        && v["reason"] == "linked_time_or_rate"
                        && v["comparison"] == "exact"
                        && v["assignment_count"] == 0
                        && v["saved"] == 999.
                        && v["linked"]
                            == json!({"subdivision":{"status":"exact","saved":0.0,"working":0.0}})
                }),
            "expected the initial clean SP2016 Reverb pre-delay selection"
        );
        // Recompute both original request hashes and the review ID in
        // this private, consumed session. replay_plan removes both packets.
        self.targets.push(Target {
            points: None,
            address,
            side: 'B',
            algorithm: "SP2016 Reverb".into(),
            control: "Pre Delay".into(),
            draft_control: None,
            current: 999.,
            min: 1.,
            max: 999.,
            step: Some(1.),
            mode: "float".into(),
            position: Some(1.),
            default: None,
            unit: "ms".into(),
        });
        let request = LiveRequest::Exercise {
            changes: vec![LiveChange {
                side: 'B',
                control: "Pre Delay".into(),
                value: 998.,
            }],
        };
        let original = self.replay_plan(&request, review)?;
        ensure!(
            original.steps.len() == 2 && original.steps.iter().all(|s| s.request.is_none()),
            "invalid H90 exercise review"
        );
        self.current.same_target(&first)?;
        first.same_target(&second)?;
        let (list, data) = working_bodies(snapshot)?;
        let frame = snapshot
            .split_inclusive(|b| *b == 0xf7)
            .nth(1)
            .context("missing interrupted H90 working frame")?;
        let frame_digest = digest(frame);
        ensure!(
            snapshot == repeat && self.current.list_body == list,
            "H90 exercise repeat or playlist disagrees"
        );
        for check in [&first, &second] {
            ensure!(
                check.working_data == data
                    && check.inventory.working_sha256 == frame_digest
                    && check.inventory.entries.len() == 99
                    && check.inventory.manifest.is_some()
                    && check.inventory.edit_marker == Some(1)
                    && check.working.edit_marker == Some(1),
                "missing or inconsistent independent H90 exercise read"
            );
        }
        wire_live::interrupted_delay(&self.baseline, &data, events)?;
        let report = json!({
            "format":"rigzen.h90.interrupted-pre-delay","version":1,
            "selection_id":self.selection,"edit_id":original.review["edit_id"],
            "exercise_verified":false,"working_restored":false,
            "discard_on_return_only":true,"return_slot":self.home,
            "changed_properties":[0,1,2,3],"subdivision":{"before":0,"after":22},
            "steps_observed":1,"saved_programs_unchanged":99,
            "events_sha256":digest(events),"snapshot_sha256":digest(snapshot),
            "first_sha256":first.inventory.fingerprint()?,
            "second_sha256":second.inventory.fingerprint()?
        });
        let proof = RestoredLibrary {
            playlist: second.inventory,
            selection_id: self.selection,
            evidence: ReturnEvidence::InterruptedPreDelay(digest(&serde_json::to_vec(&report)?)),
        };
        Ok((report, proof))
    }
}
