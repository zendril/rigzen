//! One reviewed position on a legacy display widget, followed by a fresh
//! repeat and exact reversal. A successful receipt proves only that point
//! on this selection. No input syntax or continuous range is inferred.
use super::*;
use wire_live::Sample;

pub(super) enum Expected {
    Scalar(f32),
    ProbePosition(f32),
    Measured(Box<Sample>),
}

impl Expected {
    pub(super) fn scalar(&self) -> Result<f32> {
        match self {
            Self::Scalar(value) => Ok(*value),
            Self::Measured(sample) => Ok(sample.row.value),
            Self::ProbePosition(_) => anyhow::bail!("an H90 position trial has no proposed scalar"),
        }
    }

    pub(super) fn verify(
        &self,
        before: &[u8],
        after: &[u8],
        events: &[u8],
        address: [u32; 3],
        tremolo_depth: bool,
    ) -> Result<(f32, Option<[Sample; 2]>)> {
        if let Self::Scalar(value) = self {
            return Ok((*value, None));
        }
        // Compare the complete pair of snapshots, including every mapping,
        // unrelated property and raw display string. Only one knob may move.
        let (original, actual) = if tremolo_depth {
            wire_live::tremolo::observed(before, after, events, address)?
        } else {
            let pair = wire_live::position_observation(before, after, address)?;
            if pair.0.row.widget == 42 && pair.0.row.display == pair.1.row.display {
                wire_live::rounded_time_feedback(events, after, &pair.1)?;
            } else {
                wire_live::position_feedback(events, after, &pair.1)?;
            }
            pair
        };
        let row = &actual.row;
        ensure!(
            row.address == address && matches!(row.widget, 31 | 42) && !row.tempo,
            "unexpected H90 position readback"
        );

        match self {
            Self::ProbePosition(_) => Ok((row.value, Some([original, actual]))),
            Self::Measured(point) => {
                ensure!(
                    point.matches(&actual),
                    "H90 measured position did not repeat exactly"
                );
                Ok((row.value, None))
            }
            Self::Scalar(_) => unreachable!(),
        }
    }
}

impl LiveSession {
    /// The list can be narrowed to individual advertised probes. A request
    /// cannot change the proposed position or add an ordinary edit.
    pub fn position_exercise(&self, changes: Option<Vec<LiveChange>>) -> Result<LiveRequest> {
        let changes = changes.unwrap_or_else(|| {
            self.trials
                .iter()
                .filter(|t| !t.standalone && !t.replay_only)
                .map(|t| LiveChange {
                    side: t.target.side,
                    control: t.target.control.clone(),
                    value: f64::from(t.position),
                })
                .collect()
        });
        ensure!(
            !changes.is_empty(),
            "no H90 position trials requested or available"
        );
        Ok(LiveRequest::ExercisePositions { changes })
    }

    pub(super) fn schedule_positions(
        &self,
        changes: &[LiveChange],
        steps: &mut Vec<Move>,
        summary: &mut Vec<Value>,
        replay: bool,
    ) -> Result<()> {
        ensure!(
            (1..=64).contains(&changes.len()),
            "expected 1 to 64 H90 position trials"
        );
        let mut used = BTreeSet::new();
        for change in changes {
            let trial = self
                .trials
                .iter()
                .find(|trial| {
                    trial.target.side == change.side
                        && trial.target.control == change.control
                        && f64::from(trial.position) == change.value
                })
                .context("expected a listed H90 position trial")?;
            ensure!(
                replay || !trial.replay_only,
                "this H90 position is available for replay only"
            );
            let t = &trial.target;
            ensure!(used.insert(t.address), "duplicate H90 position trial");
            if trial.standalone {
                ensure!(changes.len() == 1, "exercise this H90 position alone");
                let rows = wire_live::rows(&self.current.working_data)?;
                if let Some(activation) = self.activation(t, &rows) {
                    ensure!(activation.editable(), "inactive H90 timing selector");
                }
            }
            let baseline = Sample::original(&self.baseline, t.address)?;
            let start = baseline
                .row
                .position
                .context("missing original H90 position")?;
            let end = trial.position;
            for (from, to, reverse) in [(start, end, false), (end, start, true)] {
                let (message, hash) = wire_live::encode(t.address, to, "position")?;
                let expected = if reverse {
                    Expected::Measured(Box::new(baseline.clone()))
                } else {
                    Expected::ProbePosition(end)
                };
                summary.push(json!({
                    "side":t.side,"algorithm":t.algorithm,"control":t.control,
                    "from":from,"to":to,"unit":"position","mode":"position",
                    "original_value":baseline.row.value,"original_display":baseline.row.display,
                    "property_sha256":hash,"repeat_check":!reverse,"reverse":reverse
                }));
                steps.push(Move {
                    address: t.address,
                    micropitch_shape: false,
                    tremolo_depth: t.tremolo_depth(),
                    expected,
                    request: Some(ParameterWrite(message)),
                    repeat: !reverse,
                    reverse,
                });
            }
        }
        Ok(())
    }
}

impl LiveRevision {
    // A complete notification and repeated snapshot can establish a
    // movement below the display resolution. This grants recovery only
    // when even the raw position agrees with the original proposal.
    fn repeated_rounded_time(&self) -> bool {
        let Some([a, b]) = self.measurements.last() else {
            return false;
        };
        let Expected::ProbePosition(requested) = &self.steps[self.verified - 1].expected else {
            return false;
        };
        self.review["probe_difference"]["requested_value_verified"] == false
            && self.review["probe_difference"]["restoration_required"] == true
            && a.row.widget == 42
            && a.row.display == b.row.display
            && b.row.position == Some(*requested)
    }

    /// Recheck a stopped position change whose notification, snapshot and
    /// repeat survived. Both independent archives must match the last
    /// confirmed step. A stopped movement can only be restored.
    pub fn rechecked_position_probe(
        mut self,
        session: &mut LiveSession,
        first: WorkingObservation,
        second: WorkingObservation,
    ) -> Result<Value> {
        ensure!(
            !self.authorized
                && self.review["request"]["operation"] == "exercise_positions"
                && self.verified > 0
                && self.verified < self.steps.len()
                && self.steps[self.verified - 1].repeat
                && (self.evidence[self.verified - 1]["verified"] == true
                    || self.repeated_rounded_time())
                && self.evidence[self.verified - 1]["repeat_sha256"].is_string()
                && self.steps.iter().all(|s| s.request.is_none()),
            "expected a confirmed forward H90 position with its repeat"
        );
        first.same_target(&second)?;
        if self.repeated_rounded_time() {
            ensure!(
                first.inventory.fingerprint()? == second.inventory.fingerprint()?,
                "the two full H90 timing position archives differ"
            );
        }
        ensure!(
            self.last == first.working_data && self.last == second.working_data,
            "position measurement differs from independent H90 reads"
        );
        self.review["rechecked_position_probe"] = json!({
            "step":self.verified, "first_sha256":first.inventory.fingerprint()?,
            "second_sha256":second.inventory.fingerprint()?, "restoration_required":true
        });
        self.interrupted(session, second)
    }

    /// A separately approved return of one outstanding probe lost its
    /// final receipt. Accept only offline replay of the exact reversal,
    /// its notification and snapshot, and two complete matching reads.
    pub fn rechecked_position_restore(
        mut self,
        session: &mut LiveSession,
        first: WorkingObservation,
        second: WorkingObservation,
    ) -> Result<Value> {
        let pending = session
            .pending_position
            .as_ref()
            .context("missing interrupted H90 position trial")?;
        ensure!(
            session.restore_only
                && !self.authorized
                && self.verified == 1
                && self.steps.len() == 1
                && self.review["request"]["operation"] == "restore"
                && self.steps[0].address == pending.address
                && self.steps[0].request.is_none()
                && self.steps[0].reverse
                && matches!(self.steps[0].expected, Expected::Measured(_)),
            "expected the replayed reversal of one H90 position probe"
        );
        first.same_target(&second)?;
        ensure!(
            self.last == first.working_data && self.last == second.working_data,
            "H90 position reversal differs from independent reads"
        );
        wire_live::same(&session.baseline, &self.last)?;
        self.review["reconstructed_from_observations"] = true.into();
        self.review["rechecked_position_restore"] = json!({
            "first_sha256":first.inventory.fingerprint()?,
            "second_sha256":second.inventory.fingerprint()?,
        });
        self.complete(session, second, false)
    }

    pub(super) fn is_exercise(&self) -> bool {
        matches!(
            self.review["request"]["operation"].as_str(),
            Some("exercise" | "exercise_positions")
        )
    }

    pub(super) fn apply_measurements(
        &self,
        session: &mut LiveSession,
        interrupted: bool,
    ) -> Result<()> {
        if self.review["request"]["operation"] != "exercise_positions" {
            if !interrupted {
                session.pending_position = None;
            }
            return Ok(());
        }
        // No partial trial or reconstructed prefix can unlock a knob. A
        // verified outstanding movement may only return to its known start.
        let recovered = self.review.get("interrupted_after").is_some();
        let measured = |points: &[Sample; 2]| -> Result<Target> {
            let mut t = session
                .trials
                .iter()
                .find(|trial| trial.target.address == points[0].row.address)
                .context("unknown H90 position measurement")?
                .target
                .clone();
            t.points = Some(Box::new(points.clone()));
            Ok(t)
        };
        if interrupted {
            session.pending_position = Some(measured(
                self.measurements
                    .last()
                    .context("missing pending H90 position")?,
            )?);
        } else if !recovered {
            ensure!(
                self.measurements.len() * 2 == self.steps.len(),
                "missing H90 position measurement"
            );
            let targets = self
                .measurements
                .iter()
                .map(measured)
                .collect::<Result<Vec<_>>>()?;
            for t in targets {
                session
                    .read_only
                    .retain(|r| r["address"] != json!(t.address));
                session
                    .trials
                    .retain(|trial| trial.target.address != t.address);
                session.targets.push(t);
            }
            session.targets.sort_by_key(|t| t.address);
        }
        Ok(())
    }
}
