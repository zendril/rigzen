//! A live session follows a single library recall. Never infer an editable
//! control from the saved effect name alone. Bind every request to the clean
//! program, the current observation and the chain of verified revisions.
use super::{
    live_targets::{Target, discover},
    *,
};
use crate::h90::{
    install::{RecallObservation, RestoredLibrary},
    sysex::live_knob as wire_live,
    tone::NativeDraft,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[path = "live_session/definition.rs"]
mod definition;
pub use definition::LiveTone;
#[path = "live_session/refresh.rs"]
mod refresh;

pub struct LiveSession {
    source: Value,
    restore_only: bool,
    selection: String,
    baseline: Vec<u8>,
    current: WorkingObservation,
    targets: Vec<Target>,
    manual: refresh::Manual,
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
    Restore {},
}

impl LiveRequest {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        crate::source::change_document(bytes)
    }
}

struct Move {
    address: [u32; 3],
    expected: f32,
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
    summary.push(
        json!({"side":target.side,"algorithm":target.algorithm,"control":target.control,
            "from":from,"to":to,"unit":target.unit,"mode":mode,"property_sha256":hash,
            "repeat_check":repeat,"reverse":reverse}),
    );
    steps.push(Move {
        address: target.address,
        expected: to,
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
        let recalled = self
            .library_selection(&selection.before, clean.slot)?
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
        let targets = discover(&clean, [&self.names[0], &self.names[1]])?;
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
            restore_only: false,
            selection: id.clone(),
            baseline: clean.working_data.clone(),
            current: clean,
            targets,
            manual: refresh::Manual::default(),
            chain: id,
        })
    }
}

impl LiveSession {
    pub fn controls(&self) -> Result<Value> {
        let rows = wire_live::rows(&self.current.working_data)?;
        let mut controls = vec![];
        for t in &self.targets {
            let mut item = serde_json::to_value(t)?;
            item["original"] = json!(t.current);
            item["current"] = json!(
                rows.iter()
                    .find(|r| r.address == t.address)
                    .context("H90 control disappeared")?
                    .value
            );
            item["probe"] = json!(t.probe());
            controls.push(item);
        }
        let mut report = json!({"format":"rigzen.h90.live-controls","version":1,"working_only":true,"slot":self.current.slot,"controls":controls,
            "selection_id":self.selection,"revision_id":self.chain,"device_writes":0,"hardware_verified":false});
        if !self.manual.is_empty() {
            report["manual_controls"] = self.manual.controls(&self.targets).into();
        }
        Ok(report)
    }

    pub fn plan(&self, request: &LiveRequest) -> Result<LiveRevision> {
        self.build(request, false)
    }

    /// Recompute an earlier review including its exact entry mode. Older
    /// exercises reversed all legacy knobs via position. A replay object
    /// cannot release a write even if passed back to the live transport.
    pub fn replay_plan(&self, request: &LiveRequest, bytes: &[u8]) -> Result<LiveRevision> {
        let mut plan = self.plan(request)?;
        if serde_json::to_vec_pretty(plan.review())? != bytes
            && matches!(request, LiveRequest::Exercise { .. })
        {
            plan = self.build(request, true)?;
        }
        ensure!(
            !plan.is_empty() && serde_json::to_vec_pretty(plan.review())? == bytes,
            "H90 revision differs from the recorded review"
        );
        for step in &mut plan.steps {
            step.request = None;
        }
        Ok(plan)
    }

    fn build(&self, request: &LiveRequest, recorded_position: bool) -> Result<LiveRevision> {
        let rows = wire_live::rows(&self.current.working_data)?;
        let mut used = BTreeSet::new();
        let mut steps = vec![];
        let mut summary = vec![];
        let exercise = matches!(request, LiveRequest::Exercise { .. });
        let restore = matches!(request, LiveRequest::Restore {});
        ensure!(
            self.manual.is_empty() || !(exercise || restore),
            "restore protected H90 controls by hand before an exercise or full restoration"
        );
        ensure!(
            !self.restore_only || restore,
            "a verified interrupted exercise only permits a separately reviewed restoration"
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
                ensure!(
                    n.is_finite()
                        && n >= f64::from(target.min)
                        && n <= f64::from(target.max)
                        && (n == 0. || n as f32 != 0.),
                    "value outside the H90 control range"
                );
                // Exact original observations need not be whole display steps.
                // Validate every other input before narrowing or testing equality.
                if n != f64::from(target.current) {
                    target.validate_requested(n)?;
                }
                n as f32
            } else {
                target.current
            };
            if from == to && (!restore || row.position == target.position) {
                ensure!(!exercise, "choose a different H90 exercise value");
                return Ok(());
            }
            ensure!(
                !self.manual.protects(target),
                "protected manual H90 setting {}.{} must be restored by hand first",
                target.side,
                target.control
            );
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
                    Movement::Restore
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
                    if recorded_position {
                        Movement::RecordedPosition
                    } else {
                        Movement::Restore
                    },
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
                    change(t, Some(item.value))?;
                }
            }
            LiveRequest::Restore {} => {
                for t in &self.targets {
                    change(t, None)?;
                }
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
            digest: self.chain.clone(),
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
        let mut observed = step.expected;
        if !self.authorized
            && step.reverse
            && self.review["request"]["operation"] == "exercise"
            && self.review["steps"][self.verified]["mode"] == "position"
        {
            let row = |body: &[u8]| {
                wire_live::rows(body)?
                    .into_iter()
                    .find(|r| r.address == step.address)
                    .context("missing reversed H90 control")
            };
            let original = row(&self.before)?;
            let actual = row(&data)?;
            if step.expected == original.value && wire_live::residue_pair(&original, &actual) {
                observed = actual.value;
                self.review["position_residue"] = json!({"expected":step.expected,"observed":observed,"restoration_required":true});
            }
        }
        wire_live::changed(&self.last, &data, step.address, observed)?;
        wire_live::feedback(events, &data, step.address, observed)?;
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
                row.value == step.expected,
                "H90 repeated request would write"
            );
        }
        if step.reverse
            && observed == step.expected
            && self.review["require_restoration"] == true
            && self.review["request"]["operation"] == "exercise"
        {
            wire_live::same(&self.before, &data)?;
        }
        self.evidence.push(
            json!({"working_sha256":digest(&data),"events_sha256":digest(events),
            "repeat_sha256":repeat.map(digest),"value":observed,"verified":observed==step.expected}),
        );
        self.last = data;
        self.verified += 1;
        self.stopped = false;
        Ok(())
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
                && self.review["request"]["operation"] == "exercise"
                && !session.restore_only,
            "expected an independently observed H90 exercise"
        );
        let pending =
            self.steps[self.verified - 1].repeat || self.review.get("position_residue").is_some();
        self.review["interrupted_after"] = self.verified.into();
        self.review["reconstructed_from_observations"] = true.into();
        self.steps.truncate(self.verified);
        self.complete(session, after, pending)
    }

    pub fn finish(self, session: &mut LiveSession, after: WorkingObservation) -> Result<Value> {
        self.complete(session, after, false)
    }

    fn complete(
        self,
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
        let mut result = self.review;
        let proof = json!({"steps":self.evidence,"saved_programs_unchanged":99,"working_restored":restored,
            "edit_marker":after.working.edit_marker,"zero_write_repeats":self.steps.iter().filter(|s|s.repeat).count(),
            "after_sha256":after.inventory.fingerprint()?});
        result["verification"] = proof;
        result["result_id"] = digest(&serde_json::to_vec(&result)?).into();
        session.chain = result["result_id"].as_str().unwrap().to_owned();
        session.restore_only = interrupted;
        session.current = after;
        Ok(result)
    }
}

#[cfg(test)]
#[path = "live_session/tests.rs"]
mod tests;
