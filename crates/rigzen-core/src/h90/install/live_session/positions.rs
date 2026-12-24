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
    // Every additional endpoint retains a complete independent pair
    // with the same baseline. Never replace the original proof or allow
    // a rounded scalar to select another point.
    pub(super) fn additional_target(&self, primary: &Target, value: f64) -> Option<&Target> {
        self.additional.iter().find(|t| {
            t.address == primary.address
                && t.points
                    .as_ref()
                    .is_some_and(|pair| f64::from(pair[1].row.value) == value)
        })
    }

    pub(super) fn describe_additional(
        &self,
        target: &Target,
        row: &mut Value,
        rows: &[wire_live::Row],
    ) -> Result<()> {
        if let Some(extra) = self.additional.iter().find(|t| t.address == target.address) {
            let measured = &extra
                .points
                .as_ref()
                .context("missing additional H90 point")?[1]
                .row;
            row["allowed_values"]
                .as_array_mut()
                .context("missing H90 point pair")?
                .push(json!(measured.value));
            // Keep the original two display choices and their profile binding
            // separate. Only the exact raw value can select this working point.
            row["additional_measured_point"] = json!({
                "value":measured.value,"position":measured.position,"display":measured.display,
                "working_only":true,"save_allowed":false
            });
        } else if let Some(trial) = self
            .trials
            .iter()
            .find(|t| t.target.address == target.address && t.target.points.is_some())
            && !self.restore_only
            && self.manual.is_empty()
            && self.activation(target, rows).is_none()
            && wire_live::same(&self.baseline, &self.current.working_data).is_ok()
        {
            row["additional_position_trial"] =
                json!({"side":target.side,"control":target.control,"value":trial.position});
            row["standalone_trial"] = true.into();
        }
        Ok(())
    }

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
                    ensure!(
                        t.points.is_none() && activation.editable(),
                        "dependent H90 position"
                    );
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

fn distinct(prior: &[Sample; 2], next: &Sample) -> bool {
    prior.iter().all(|point| {
        let (a, b) = (&point.row, &next.row);
        point.position_shape() == next.position_shape()
            && a.legacy_position == b.legacy_position
            && a.address == b.address
            && a.object == b.object
            && a.name == b.name
            && a.widget == b.widget
            && a.min == b.min
            && a.max == b.max
            && a.resolution == b.resolution
            && a.value != b.value
            && a.display != b.display
            && a.position != b.position
    })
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
        &mut self,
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
            for mut t in targets {
                let trial = session
                    .trials
                    .iter()
                    .find(|trial| trial.target.address == t.address)
                    .context("missing H90 position trial")?;
                if let Some(prior) = &trial.target.points {
                    let points = t.points.as_ref().context("missing additional H90 pair")?;
                    ensure!(
                        self.steps.len() == 2
                            && trial.standalone
                            && !trial.replay_only
                            && prior[0].matches(&points[0])
                            && !session
                                .additional
                                .iter()
                                .any(|old| old.address == t.address),
                        "inconsistent additional H90 position trial"
                    );
                    // Complete the reversal even if a second position yields
                    // an ambiguous scalar or display. It unlocks no new point.
                    let accepted = distinct(prior, &points[1]);
                    self.review["additional_point"] =
                        json!({"accepted":accepted,"working_only":true,"save_allowed":false});
                    session
                        .trials
                        .retain(|trial| trial.target.address != t.address);
                    if accepted {
                        session.additional.push(t);
                    }
                } else {
                    if let Some(accepted) = trial.confirmed_object_grid(&t) {
                        self.review["object_grid_trial"] =
                            json!({"accepted":accepted, "working_only":true,"save_allowed":false});
                        if !accepted {
                            session
                                .trials
                                .retain(|trial| trial.target.address != t.address);
                            for row in session
                                .read_only
                                .iter_mut()
                                .filter(|r| r["address"] == json!(t.address))
                            {
                                row.as_object_mut()
                                    .context("missing H90 object row")?
                                    .remove("position_trial");
                                row["position_trial_blocker"] = "unconfirmed_object_grid".into();
                            }
                            continue;
                        }
                    }
                    // The exercise receipt remains a working reversal. A
                    // separate save probe may now verify the native field
                    // against this exact pair on the pinned selection.
                    if trial.standalone && !trial.replay_only && t.draft_control.is_none() {
                        t.draft_control = t.grid_save_label();
                    }
                    let next = trial.additional(&t);
                    session
                        .read_only
                        .retain(|r| r["address"] != json!(t.address));
                    session
                        .trials
                        .retain(|trial| trial.target.address != t.address);
                    session.trials.extend(next);
                    session.targets.push(t);
                }
            }
            session.targets.sort_by_key(|t| t.address);
        }
        Ok(())
    }
}
