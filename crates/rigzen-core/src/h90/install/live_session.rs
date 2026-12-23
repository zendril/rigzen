//! A live session follows a single library recall. Never infer an editable
//! control from the saved effect name alone. Bind every request to the clean
//! program, the current observation and the chain of verified revisions.
use super::{
    live_targets::{Target, discover},
    *,
};
use crate::h90::{
    install::{ClosedLibraryReturn, RecallObservation, RestoredLibrary, ReturnEvidence},
    sysex::live_knob as wire_live,
    tone::NativeDraft,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[path = "live_session/activation.rs"]
mod activation;
#[path = "live_session/definition.rs"]
mod definition;
pub use definition::LiveTone;
#[path = "live_session/interrupted_delay.rs"]
mod interrupted_delay;
#[path = "live_session/interrupted_position.rs"]
mod interrupted_position;
#[path = "live_session/positions.rs"]
mod positions;
use positions::Expected;
#[path = "live_session/refresh.rs"]
mod refresh;
#[path = "live_session/reversals.rs"]
mod reversals;
#[path = "live_session/save.rs"]
mod save;
#[path = "live_session/stutter.rs"]
mod stutter;
pub use save::LiveSaved;

pub struct LiveSession {
    source: Value,
    home: u8,
    restore_only: bool,
    selection: String,
    baseline: Vec<u8>,
    current: WorkingObservation,
    targets: Vec<Target>,
    trials: Vec<live_targets::Trial>,
    additional: Vec<Target>,
    pending_position: Option<Target>,
    // Only a complete, standalone exercise on this selection can open
    // a restricted control for working edits at its exact address.
    tested_standalone: BTreeSet<[u32; 3]>,
    read_only: Vec<Value>,
    manual: refresh::Manual,
    // A matching full refresh can confirm only the preceding review.
    rechecked_revision: Option<String>,
    // Inventory evidence only. Never consulted when authorizing a change.
    exercised: reversals::Reversals,
    chain: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct LiveChange {
    pub side: char,
    pub control: String,
    pub value: f64,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum LiveRequest {
    Change { changes: Vec<LiveChange> },
    Exercise { changes: Vec<LiveChange> },
    ExercisePositions { changes: Vec<LiveChange> },
    Restore {},
}

impl LiveRequest {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        crate::source::change_document(bytes)
    }
}

struct Move {
    address: [u32; 3],
    micropitch_shape: bool,
    tremolo_depth: bool,
    expected: Expected,
    request: Option<ParameterWrite>,
    repeat: bool,
    reverse: bool,
}

pub struct LiveRevision {
    review: Value,
    steps: Vec<Move>,
    list: String,
    before: Vec<u8>,
    last: Vec<u8>,
    authorized: bool,
    sent: usize,
    verified: usize,
    stopped: bool,
    chain: String,
    evidence: Vec<Value>,
    measurements: Vec<[wire_live::Sample; 2]>,
}

enum Movement {
    Change,
    Probe,
    Restore,
    RestoreScalar,
    RecordedPosition,
}

fn push(
    steps: &mut Vec<Move>,
    summary: &mut Vec<Value>,
    target: &Target,
    from: f32,
    to: f32,
    movement: Movement,
) -> Result<()> {
    let repeat = matches!(movement, Movement::Probe);
    let reverse = matches!(
        movement,
        Movement::Restore | Movement::RecordedPosition | Movement::RestoreScalar
    );
    let (mode, wire_value) = if matches!(movement, Movement::RestoreScalar)
        || matches!(movement, Movement::Restore) && target.restore_by_value()
    {
        ensure!(
            target.mode == "display" && to == target.current,
            "expected a recorded H90 scalar"
        );
        ("display", to)
    } else {
        target.wire_value(to, reverse)?
    };
    let (message, hash) = wire_live::encode(target.address, wire_value, mode)?;
    let mut item = json!({"side":target.side,"algorithm":target.algorithm,"control":target.control,
            "from":from,"to":to,"unit":target.unit,"mode":mode,"property_sha256":hash,
            "repeat_check":repeat,"reverse":reverse});
    let expected = if let Some(points) = &target.points {
        let point = &points[usize::from(!reverse)];
        item["position"] = json!(wire_value);
        item["display"] = json!(point.row.display);
        Expected::Measured(Box::new(point.clone()))
    } else {
        Expected::Scalar(to)
    };
    summary.push(item);
    steps.push(Move {
        address: target.address,
        micropitch_shape: target.micropitch_shape(),
        tremolo_depth: target.tremolo_depth(),
        expected,
        request: Some(ParameterWrite(message)),
        repeat,
        reverse,
    });
    Ok(())
}

impl NativeDraft {
    pub fn live_session(
        &self,
        selection: &RecallObservation,
        clean: WorkingObservation,
    ) -> Result<LiveSession> {
        self.audition_session(selection, clean, None)
    }

    pub fn audition_session(
        &self,
        selection: &RecallObservation,
        clean: WorkingObservation,
        previous: Option<&ClosedLibraryReturn>,
    ) -> Result<LiveSession> {
        let recalled = self
            .library_audition(&selection.before, clean.slot, previous)?
            .verify(selection)?;
        ensure!(
            selection.after.fingerprint()? == clean.inventory.fingerprint()?
                && clean.inventory.entries.len() == 99
                && clean.working.edit_marker.is_none()
                && recalled["saved_playlist_unchanged"] == true
                && recalled["routing_match"] == true,
            "H90 session requires the clean, verified library recall"
        );
        let id = recalled["selection_id"]
            .as_str()
            .context("missing H90 selection ID")?
            .to_owned();
        let live_targets::Discovery {
            targets,
            read_only,
            trials,
        } = live_targets::inventory(&clean, [&self.names[0], &self.names[1]])?;
        let mut addresses = BTreeSet::new();
        let mut keys = BTreeSet::new();
        ensure!(
            targets
                .iter()
                .all(|t| addresses.insert(t.address) && keys.insert((t.side, &t.control))),
            "ambiguous H90 live control"
        );
        Ok(LiveSession {
            source: self.report["definition"].clone(),
            home: selection
                .before
                .working
                .context("missing original H90 selection")?,
            restore_only: false,
            selection: id.clone(),
            baseline: clean.working_data.clone(),
            current: clean,
            targets,
            trials,
            additional: Vec::new(),
            pending_position: None,
            tested_standalone: BTreeSet::new(),
            read_only,
            manual: refresh::Manual::default(),
            rechecked_revision: None,
            exercised: reversals::Reversals::default(),
            chain: id,
        })
    }
}

impl LiveSession {
    /// Internal only. Bind each example to the actual directory, profile and
    /// saved library bytes. Never publish this identifier in inventory output.
    pub(crate) fn inventory_id(&self, library: &crate::h90::factory::Library) -> Result<String> {
        let profile = self.current.inventory.device_profile()?;
        ensure!(
            profile == library.profile(),
            "different H90 inventory profile"
        );
        let programs: Vec<_> = library
            .programs
            .iter()
            .map(|(n, b)| (*n, crate::digest(b)))
            .collect();
        Ok(crate::digest(&serde_json::to_vec(&(
            &profile.fingerprint,
            crate::digest(&library.count),
            crate::digest(&library.directory),
            programs,
        ))?))
    }

    pub(crate) fn inventory_revision(&self) -> &str {
        &self.chain
    }

    pub(crate) fn inventory_pair(&self) -> Result<[&str; 2]> {
        if self.chain != self.selection {
            self.restored()
                .context("H90 example must finish restored")?;
        }
        Ok([
            self.source["a"]["algorithm"]
                .as_str()
                .context("missing H90 algorithm A")?,
            self.source["b"]["algorithm"].as_str().unwrap_or("Thru"),
        ])
    }

    /// Match the exact label on a pair that passed a selection-bound
    /// qualification. The ordinary plan, conflict and reversal checks
    /// still run on the corresponding measured scalar.
    pub fn display_value(&self, side: char, control: &str, label: &str) -> Result<f64> {
        ensure!(
            !self.restore_only,
            "restore the interrupted H90 change first"
        );
        let report = self.controls()?;
        let item = report["controls"]
            .as_array()
            .context("missing H90 controls")?
            .iter()
            .find(|v| v["side"] == json!(side) && v["control"] == control)
            .context("unknown or protected H90 control")?;
        ensure!(
            item["display_choices"]
                .as_array()
                .is_some_and(|choices| choices.iter().any(|s| s == label)),
            "expected an exact qualified H90 display choice"
        );
        let point = item["measured_points"]
            .as_array()
            .context("unmeasured H90 display")?
            .iter()
            .find(|p| p["display"] == label)
            .context("unmeasured H90 choice")?;
        point["value"].as_f64().context("missing H90 point value")
    }

    pub fn controls(&self) -> Result<Value> {
        let rows = wire_live::readback_rows(&self.current.working_data, self.restore_only)?;
        let mut controls = vec![];
        let mut read_only = self.read_only.clone();
        for trial in self
            .trials
            .iter()
            .filter(|t| t.standalone && !t.replay_only && t.target.points.is_none())
        {
            let t = &trial.target;
            let item = read_only
                .iter_mut()
                .find(|r| r["address"] == json!(t.address))
                .context("missing H90 position candidate")?;
            item["standalone_trial"] = true.into();
            let active = if let Some(condition) = self.activation(t, &rows) {
                item["activation"] = condition.describe();
                if !condition.editable() {
                    item["reason"] = "requires_selector".into();
                }
                condition.editable()
            } else {
                true
            };
            if !active
                || self.restore_only
                || !self.manual.is_empty()
                || wire_live::same(&self.baseline, &self.current.working_data).is_err()
            {
                item.as_object_mut()
                    .context("invalid position candidate")?
                    .remove("position_trial");
            }
        }
        for t in &self.targets {
            let mut item = serde_json::to_value(t)?;
            item["original"] = json!(t.current);
            let row = rows
                .iter()
                .find(|r| r.address == t.address)
                .context("H90 control disappeared")?;
            item["current"] = json!(row.value);
            item["original_position"] = json!(t.position);
            live_targets::describe_value(&mut item, row);
            item["protected"] = self.manual.protects(t).into();
            if t.tremolo_depth() {
                item["current_label"] = json!(row.name);
                item["dependent_label"] = json!({"200":"Stereo Depth","50":"Mono Depth"});
            } else if t.micropitch_shape() {
                item["choices"] = json!(["-ENV", "LFO"]);
                item["dependent_label"] = json!({"LFO":"Mod Rate", "-ENV":"Mod Sens"});
            } else if t.algorithm == "MicroPitch"
                && t.control == "Mod Rate"
                && row.name != t.control
            {
                item["current_label"] = json!(row.name);
            }
            if t.guarded_numeric() {
                item["working_restriction"] = "standalone_revision".into();
            }
            if t.standalone() && !self.standalone_available(t, row, &mut item) {
                read_only.push(item);
                continue;
            }
            if let Some(condition) = self.activation(t, &rows) {
                item["activation"] = condition.describe();
                if !condition.editable() {
                    item["reason"] = "requires_selector".into();
                    item["editable"] = false.into();
                    item["assignment_count"] = 0.into();
                    if condition.exercise() {
                        item["exercise_only"] =
                            json!({"side":t.side,"control":t.control,"value":t.probe()});
                    }
                    read_only.push(item);
                    continue;
                }
            }
            item["probe"] = json!(t.probe());
            if let Some(values) = t.verified_values() {
                item["allowed_values"] = json!(values);
                item["step"] = Value::Null;
            }
            if let Some(points) = &t.points {
                item["measured_points"] = json!(points.each_ref().map(|sample| {
                    json!({"value":sample.row.value,"display":sample.row.display,"position":sample.row.position})
                }));
                if !self.restore_only
                    && !self.manual.protects(t)
                    && crate::inventory::profile::qualification::measured::approved(
                        &self.selection,
                        t.address,
                        &item["measured_points"],
                    )
                {
                    item["display_choices"] =
                        json!(points.each_ref().map(|sample| &sample.row.display));
                }
                self.describe_additional(t, &mut item, &rows)?;
            }
            controls.push(item);
        }
        let mut report = json!({"format":"rigzen.h90.live-controls","version":1,"working_only":true,"slot":self.current.slot,"controls":controls,
            "read_only_controls":read_only,
            "knobs":{"editable":controls.iter().filter(|v|v["address"][1]==6).count(),
                "read_only":read_only.iter().filter(|v|v["address"][1]==6).count()},
            "selection_id":self.selection,"revision_id":self.chain,"device_writes":0,"hardware_verified":false});
        if !self.manual.is_empty() {
            report["manual_controls"] = self.manual.controls(&self.targets).into();
        }
        if self.restore_only {
            report["restoration_required"] = true.into();
        }
        Ok(report)
    }

    /// Produce the same concrete request an operator can review by hand.
    /// Limit automatic probes to independent effect knobs. A single
    /// unrepresentable value blocks the entire exercise.
    pub fn knob_exercise(&self) -> Result<LiveRequest> {
        ensure!(
            self.manual.is_empty() && !self.restore_only,
            "resolve protected or interrupted H90 work before a knob exercise"
        );
        wire_live::same(&self.baseline, &self.current.working_data)?;
        let rows = wire_live::rows(&self.current.working_data)?;
        let mut changes = Vec::new();
        for target in self.targets.iter().filter(|t| t.address[1] == 6) {
            if target.standalone() {
                continue;
            }
            if self
                .activation(target, &rows)
                .is_some_and(|s| !s.exercise())
            {
                continue;
            }
            let value = target.probe().with_context(|| {
                format!(
                    "no reversible probe for H90 {}.{}",
                    target.side, target.control
                )
            })?;
            changes.push(LiveChange {
                side: target.side,
                control: target.control.clone(),
                value: f64::from(value),
            });
        }
        ensure!(
            (1..=64).contains(&changes.len()),
            "an automatic H90 exercise needs 1 to 64 eligible effect knobs"
        );
        Ok(LiveRequest::Exercise { changes })
    }

    pub fn plan(&self, request: &LiveRequest) -> Result<LiveRevision> {
        self.build(request, None)
    }

    /// Recompute an earlier review including its exact entry mode. Older
    /// plans reversed some or all display knobs via position. A replay object
    /// cannot release a write even if passed back to the live transport.
    pub fn replay_plan(&self, request: &LiveRequest, bytes: &[u8]) -> Result<LiveRevision> {
        // Regenerate every address, value, request digest and review ID.
        crate::check_size(bytes)?;
        let recorded: Value = serde_json::from_slice(bytes)?;
        let mut plan = self.build(request, Some(&recorded))?;
        ensure!(
            !plan.is_empty() && serde_json::to_vec_pretty(plan.review())? == bytes,
            "H90 revision differs from the recorded review"
        );
        for step in &mut plan.steps {
            step.request = None;
        }
        Ok(plan)
    }

    fn build(&self, request: &LiveRequest, recorded: Option<&Value>) -> Result<LiveRevision> {
        let rows = wire_live::readback_rows(&self.current.working_data, self.restore_only)?;
        let mut used = BTreeSet::new();
        let mut steps = vec![];
        let mut summary = vec![];
        let exercise = matches!(
            request,
            LiveRequest::Exercise { .. } | LiveRequest::ExercisePositions { .. }
        );
        let restore = matches!(request, LiveRequest::Restore {});
        ensure!(
            self.manual.is_empty() || !(exercise || restore),
            "restore protected H90 controls by hand before an exercise or full restoration"
        );
        ensure!(
            !self.restore_only || restore,
            "an interrupted H90 revision only permits a separately reviewed restoration"
        );
        if exercise {
            wire_live::same(&self.baseline, &self.current.working_data)?;
        }
        let mut change = |target: &Target, value: Option<f64>| -> Result<()> {
            ensure!(used.insert(target.address), "duplicate H90 control");
            let row = rows
                .iter()
                .find(|r| r.address == target.address)
                .context("missing H90 control")?;
            let from = row.value;
            let to = if let Some(n) = value {
                // Exact original observations need not be whole display steps.
                // For other inputs use the declared domain, including decimal
                // endpoints whose f32 representation lies just inside the range.
                if n == f64::from(target.current) {
                    ensure!(
                        n.is_finite() && (target.min..=target.max).contains(&target.current),
                        "value outside the H90 control range"
                    );
                } else {
                    // Past exercises can document a rejected probe. Limit
                    // that domain to offline replay with no deliverable packet.
                    if recorded.is_some()
                        && exercise
                        && target.points.is_none()
                        && !target.guarded_numeric()
                    {
                        target.validate_domain(n)?;
                    } else {
                        target.validate_requested(n)?;
                    }
                }
                n as f32
            } else {
                target.current
            };
            if from == to && (!restore || row.position == target.position) {
                ensure!(!exercise, "choose a different H90 exercise value");
                return Ok(());
            }
            if target.micropitch_shape() {
                let rate = self
                    .targets
                    .iter()
                    .find(|t| t.address == [target.address[0], 6, 8])
                    .context("missing MicroPitch rate")?;
                ensure!(
                    !self.manual.protects(rate)
                        && !matches!(request, LiveRequest::Change{changes}
                        if changes.iter().any(|c| c.side == target.side && c.control == rate.control)),
                    "keep MicroPitch Shape separate from Mod Rate"
                );
            }
            if target.standalone() {
                self.check_standalone(target, row, &rows, request, &steps)?;
            }
            if recorded.is_none()
                && !restore
                && (exercise
                    || to != target.current
                    || (target.algorithm == "Stutter"
                        && matches!(target.control.as_str(), "Chance" | "Env Sens")))
                && let Some(condition) = self.activation(target, &rows)
            {
                condition.validate(target.side, request)?;
                ensure!(
                    condition.editable() || target.probe() == Some(to),
                    "use the exact H90 exercise_only probe"
                );
            }
            ensure!(
                !self.manual.protects(target),
                "protected manual H90 setting {}.{} must be restored by hand first",
                target.side,
                target.control
            );
            let restoration = |index: usize| {
                if target.mode == "display"
                    && recorded.is_some_and(|review| review["steps"][index]["mode"] == "position")
                {
                    Movement::RecordedPosition
                } else {
                    Movement::Restore
                }
            };
            let index = steps.len();
            push(
                &mut steps,
                &mut summary,
                target,
                from,
                to,
                if exercise {
                    Movement::Probe
                } else if restore && self.restore_only && target.mode == "display" && from != to {
                    let original = wire_live::rows(&self.baseline)?
                        .into_iter()
                        .find(|r| r.address == target.address)
                        .context("missing original H90 setting")?;
                    if wire_live::residue_pair(&original, row) {
                        Movement::RestoreScalar
                    } else {
                        ensure!(
                            row.position != target.position,
                            "unexpected H90 scalar recovery"
                        );
                        Movement::Restore
                    }
                } else if to == target.current {
                    restoration(index)
                } else {
                    Movement::Change
                },
            )?;
            if exercise {
                push(
                    &mut steps,
                    &mut summary,
                    target,
                    to,
                    from,
                    restoration(index + 1),
                )?;
            }
            Ok(())
        };
        match request {
            LiveRequest::Change { changes } | LiveRequest::Exercise { changes } => {
                ensure!(
                    (1..=64).contains(&changes.len()),
                    "expected 1 to 64 H90 controls"
                );
                for item in changes {
                    let t = self
                        .targets
                        .iter()
                        .find(|t| t.side == item.side && t.control == item.control)
                        .with_context(|| {
                            format!("unavailable H90 control {}.{}", item.side, item.control)
                        })?;
                    change(
                        self.additional_target(t, item.value).unwrap_or(t),
                        Some(item.value),
                    )?;
                }
            }
            LiveRequest::Restore {} => {
                for t in self.restore_targets() {
                    change(t, None)?;
                }
            }
            LiveRequest::ExercisePositions { changes } => {
                self.schedule_positions(changes, &mut steps, &mut summary, recorded.is_some())?;
            }
        }
        ensure!(steps.len() <= 128, "H90 request exceeds 128 steps");
        let mut review = json!({"format":"rigzen.h90.live-revision","version":1,"slot":self.current.slot,
            "selection_id":self.selection,"revision_id":self.chain,"request":request,"steps":summary,
            "edit_count":steps.len(),"working_only":true,"saves":0,"imports":0,"selections":0,"retry":false,
            "saved_programs_to_preserve":99,"require_restoration":exercise||restore});
        review["edit_id"] = digest(&serde_json::to_vec(&(
            &review,
            &self.current.working_body,
            &self.current.list_body,
            self.current.inventory.fingerprint()?,
        ))?)
        .into();
        Ok(LiveRevision {
            review,
            steps,
            list: self.current.list_body.clone(),
            before: self.current.working_data.clone(),
            last: self.current.working_data.clone(),
            authorized: false,
            sent: 0,
            verified: 0,
            stopped: false,
            chain: self.chain.clone(),
            evidence: vec![],
            measurements: vec![],
        })
    }

    pub fn restored(&self) -> Result<RestoredLibrary> {
        ensure!(
            self.manual.is_empty(),
            "restore protected H90 controls by hand before returning"
        );
        ensure!(
            !self.restore_only && self.chain != self.selection,
            "missing complete H90 revision history"
        );
        wire_live::same(&self.baseline, &self.current.working_data)?;
        Ok(RestoredLibrary {
            playlist: self.current.inventory.clone(),
            selection_id: self.selection.clone(),
            evidence: ReturnEvidence::Reversal(self.chain.clone()),
        })
    }
}
impl LiveRevision {
    pub fn review(&self) -> &Value {
        &self.review
    }
    pub fn len(&self) -> usize {
        self.steps.len()
    }
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }
    pub fn needs_repeat(&self) -> bool {
        self.steps.get(self.verified).is_some_and(|s| s.repeat)
    }

    pub fn authorize(
        &mut self,
        session: &LiveSession,
        id: &str,
        fresh: &WorkingObservation,
    ) -> Result<()> {
        ensure!(
            !self.authorized
                && !self.stopped
                && self.steps.iter().all(|s| s.request.is_some())
                && self.verified == 0
                && self.sent == 0
                && self.chain == session.chain
                && self.review["edit_id"] == id,
            "stale H90 edit review"
        );
        session.current.same_target(fresh)?;
        ensure!(
            self.before == fresh.working_data,
            "H90 working state changed after preview"
        );
        self.authorized = true;
        Ok(())
    }

    pub fn next_write(&mut self) -> Result<ParameterWrite> {
        ensure!(
            self.authorized && !self.stopped && self.sent == self.verified,
            "H90 revision cannot advance"
        );
        let step = self
            .steps
            .get_mut(self.sent)
            .context("no remaining H90 edit")?;
        self.sent += 1;
        step.request.take().context("already claimed H90 edit")
    }

    /// Verify one journal observation. Offline replay never releases a packet.
    pub fn observe(&mut self, events: &[u8], snapshot: &[u8], repeat: Option<&[u8]>) -> Result<()> {
        ensure!(
            !self.stopped
                && self.review.get("position_residue").is_none()
                && self.review.get("probe_difference").is_none()
                && (!self.authorized || self.sent == self.verified + 1),
            "unexpected H90 step"
        );
        self.stopped = true;
        let step = self
            .steps
            .get(self.verified)
            .context("extra H90 observation")?;
        let (list, data) = working_bodies(snapshot)?;
        ensure!(list == self.list, "playlist changed during H90 revision");
        let state = sysex::inspect(snapshot)?
            .working
            .context("missing H90 readback")?;
        ensure!(
            state.slot == self.review["slot"].as_u64().context("missing H90 slot")? as u32
                && (state.edit_marker == Some(1) || step.reverse && state.edit_marker.is_none()),
            "expected the same program and a valid edit marker"
        );
        let (expected, measurement) =
            step.expected
                .verify(&self.last, &data, events, step.address, step.tremolo_depth)?;
        let mut observed = expected;
        if !self.authorized
            && step.reverse
            && self.review["request"]["operation"] == "exercise"
            && self.review["steps"][self.verified]["mode"] == "position"
        {
            let row = |body: &[u8]| {
                wire_live::readback_rows(body, true)?
                    .into_iter()
                    .find(|r| r.address == step.address)
                    .context("missing reversed H90 control")
            };
            let original = row(&self.before)?;
            let actual = row(&data)?;
            if expected == original.value && wire_live::residue_pair(&original, &actual) {
                observed = actual.value;
                self.review["position_residue"] =
                    json!({"expected":expected,"observed":observed,"restoration_required":true});
            }
        }
        // A rounded display does not prove the requested numeric value.
        // Offline only, retain the independently repeated value so a failed
        // exercise can be unwound. No further exercise step is accepted.
        if !self.authorized
            && step.repeat
            && step.request.is_none()
            && self.review["request"]["operation"] == "exercise"
            && self.review["steps"][self.verified]["mode"] == "display"
        {
            let row = wire_live::rows(&data)?
                .into_iter()
                .find(|r| r.address == step.address)
                .context("missing H90 exercise readback")?;
            if rounded_probe(row.widget, row.value, row.display.as_deref(), expected) {
                observed = row.value;
                self.review["probe_difference"] = json!({"requested":expected,"observed":observed,
                    "restoration_required":true,"requested_value_verified":false});
            }
        }
        if step.micropitch_shape {
            wire_live::micropitch::verify(&self.last, &data, events, step.address, observed)?;
        } else if matches!(step.expected, Expected::Scalar(_)) {
            wire_live::changed(&self.last, &data, step.address, observed)?;
            wire_live::feedback(events, &data, step.address, observed)?;
        }
        ensure!(
            step.repeat == repeat.is_some(),
            "missing or unexpected H90 repeat observation"
        );
        if let Some(repeat) = repeat {
            let (list, again) = working_bodies(repeat)?;
            ensure!(
                list == self.list && again == data,
                "working state changed before the repeated H90 request"
            );
            let row = wire_live::rows(&again)?
                .into_iter()
                .find(|r| r.address == step.address)
                .context("missing H90 repeated value")?;
            ensure!(
                row.value == observed,
                "H90 repeated observation differs from the readback"
            );
        }
        if step.reverse
            && observed == expected
            && self.review["require_restoration"] == true
            && self.is_exercise()
        {
            wire_live::same(&self.before, &data)?;
        }
        let mut evidence = json!({"working_sha256":digest(&data),"events_sha256":digest(events),
            "repeat_sha256":repeat.map(digest),"value":observed,"verified":observed==expected});
        if let (Expected::ProbePosition(position), Some(points)) = (&step.expected, measurement) {
            let actual = &points[1].row;
            if actual.position != Some(*position) || actual.display == points[0].row.display {
                // Stop delivery on any disagreement. Only a separate offline
                // replay with all changed properties confirmed and repeated can
                // identify the pending point for a new reversal review.
                ensure!(
                    !self.authorized && step.request.is_none() && step.repeat,
                    "H90 position or display did not confirm the trial"
                );
                self.review["probe_difference"] = json!({
                    "requested_position":position,"observed_position":actual.position,
                    "restoration_required":true,"requested_value_verified":false
                });
                evidence["verified"] = false.into();
            }
            evidence["position"] = json!(actual.position);
            evidence["display"] = json!(actual.display);
            self.measurements.push(points);
        }
        self.evidence.push(evidence);
        self.last = data;
        self.verified += 1;
        self.stopped = false;
        Ok(())
    }

    /// Recover the final forward movement only when its notification survived
    /// and two complete reads agree. This consumes the plan, leaves the
    /// session restore-only and never creates a replacement delivery.
    pub fn rechecked_probe(
        mut self,
        session: &mut LiveSession,
        events: &[u8],
        first: WorkingObservation,
        snapshot: &[u8],
        second: WorkingObservation,
        repeat: &[u8],
    ) -> Result<Value> {
        ensure!(
            !self.authorized && self.needs_repeat() && self.is_exercise(),
            "expected a stopped H90 exercise with a missing forward observation"
        );
        first.same_target(&second)?;
        ensure!(
            first.working_data == second.working_data,
            "H90 working state changed between independent reads"
        );
        self.observe(events, snapshot, Some(repeat))?;
        ensure!(
            self.last == first.working_data && self.review.get("probe_difference").is_none(),
            "independent H90 reads do not confirm the requested value"
        );
        self.review["rechecked_probe"] = json!({
            "step": self.verified, "first_sha256": first.inventory.fingerprint()?,
            "second_sha256": second.inventory.fingerprint()?,
            "restoration_required": true
        });
        self.interrupted(session, second)
    }

    /// Preserve only the independently observed prefix of an exercise.
    /// Never resume the exercise or release another request from it.
    pub fn interrupted(
        mut self,
        session: &mut LiveSession,
        after: WorkingObservation,
    ) -> Result<Value> {
        ensure!(
            !self.authorized
                && !self.stopped
                && self.verified > 0
                && self.verified <= self.steps.len()
                && self.is_exercise()
                && !session.restore_only,
            "expected an independently observed H90 exercise"
        );
        let pending =
            self.steps[self.verified - 1].repeat || self.review.get("position_residue").is_some();
        // A timing movement below the display resolution has no independent
        // label notification. The ordinary one-read prefix must not bypass
        // the retained repeat, exact requested position and both full reads.
        if self.measurements.last().is_some_and(|[start, stop]| {
            start.row.widget == 42 && start.row.display == stop.row.display
        }) {
            ensure!(
                self.review["rechecked_position_probe"].is_object(),
                "a stopped H90 timing position with unchanged display requires both complete reads"
            );
        }
        self.review["interrupted_after"] = self.verified.into();
        self.review["reconstructed_from_observations"] = true.into();
        self.steps.truncate(self.verified);
        self.complete(session, after, pending)
    }

    /// A first batch with no final receipt may be unwound, never resumed or
    /// saved. Require every surviving notification and exact per-step read,
    /// then two complete observations agreeing with that prefix. A later
    /// batch could roll back accepted work and is intentionally ineligible.
    pub fn rechecked_change(
        mut self,
        session: &mut LiveSession,
        first: WorkingObservation,
        second: WorkingObservation,
    ) -> Result<Value> {
        ensure!(
            !self.authorized
                && !self.stopped
                && self.verified > 0
                && self.review["request"]["operation"] == "change"
                && self
                    .steps
                    .iter()
                    .all(|s| s.request.is_none() && !s.reverse && !s.repeat)
                && self.chain == session.selection
                && self.before == session.baseline
                && session.manual.is_empty()
                && !session.restore_only,
            "expected a replayed H90 change from the clean selection"
        );
        first.same_target(&second)?;
        for read in [&first, &second] {
            ensure!(
                read.working_data == self.last
                    && read.inventory.entries.len() == 99
                    && read.inventory.manifest.is_some()
                    && read.inventory.edit_marker == Some(1)
                    && read.working.edit_marker == Some(1),
                "incomplete or conflicting H90 change observations"
            );
        }
        self.review["interrupted_after"] = self.verified.into();
        self.review["reconstructed_from_observations"] = true.into();
        self.review["restoration_required"] = true.into();
        self.review["rechecked_change"] = json!({
            "first_sha256": first.inventory.fingerprint()?,
            "second_sha256": second.inventory.fingerprint()?,
        });
        self.steps.truncate(self.verified);
        self.complete(session, second, true)
    }

    pub fn finish(self, session: &mut LiveSession, after: WorkingObservation) -> Result<Value> {
        self.complete(session, after, false)
    }

    fn complete(
        mut self,
        session: &mut LiveSession,
        after: WorkingObservation,
        interrupted: bool,
    ) -> Result<Value> {
        ensure!(
            !self.stopped && self.verified == self.steps.len() && self.chain == session.chain,
            "incomplete H90 revision"
        );
        session.current.same_target(&after)?;
        ensure!(
            self.last == after.working_data,
            "H90 working state drift at final read"
        );
        let restored = wire_live::same(&session.baseline, &after.working_data).is_ok();
        ensure!(
            if interrupted {
                !restored
            } else {
                self.review["require_restoration"] != true || restored
            },
            "unexpected H90 restoration state"
        );
        self.apply_measurements(session, interrupted)?;
        if !interrupted && restored {
            self.confirm_standalone(session);
        }
        self.record_reversals(session, restored);
        let mut result = self.review;
        let proof = json!({"steps":self.evidence,"saved_programs_unchanged":99,"working_restored":restored,
            "edit_marker":after.working.edit_marker,"zero_write_repeats":self.steps.iter().zip(&self.evidence).filter(|(s,e)|s.repeat && e["verified"]==true).count(),
            "after_sha256":after.inventory.fingerprint()?});
        result["verification"] = proof;
        result["result_id"] = digest(&serde_json::to_vec(&result)?).into();
        session.chain = result["result_id"].as_str().unwrap().to_owned();
        session.rechecked_revision = None;
        session.restore_only = interrupted;
        session.current = after;
        Ok(result)
    }
}

fn rounded_probe(widget: u32, value: f32, label: Option<&str>, expected: f32) -> bool {
    widget == 31
        && value != expected
        && value.round() == expected
        && label.is_some_and(|s| s.trim() == expected.to_string())
}

#[cfg(test)]
#[path = "live_session/tests.rs"]
mod tests;
