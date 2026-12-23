//! Shared three-way decisions for working H90 edits and offline revisions.
use super::variation::Knob;
use crate::h90::models::WorkingInput;
use crate::sound::revision::{Decision, compare};
use serde_json::{Value, json};

#[derive(Default)]
pub(in crate::h90) struct Delta<'a> {
    pub edits: Vec<Value>,
    pub blockers: Vec<Value>,
    pub preserved: Vec<Value>,
    pub pending: Vec<&'a Knob>,
}

impl<'a> Delta<'a> {
    pub fn consider(
        &mut self,
        knob: &'a Knob,
        current: f32,
        baseline: f32,
        previous: Option<f32>,
        check: impl FnOnce(WorkingInput) -> Option<&'static str>,
    ) {
        let side = knob.side;
        let field = &knob.model.controls[knob.index];
        let requested = knob.requested as f32;
        let decision = compare(previous.as_ref(), &current, &requested);
        if decision == Decision::Matched {
            return;
        }
        if decision == Decision::Preserve {
            self.preserved
                .push(json!({"side":side,"key":field.key,"working":current,"requested":requested}));
            return;
        }
        let mut change = json!({"side":side,"control":field.name,"unit":field.unit,"from":current,"to":requested});
        let input = knob.model.working_input(side, knob.index);
        let problem = if current != baseline
            || decision == Decision::Conflict
            || (previous.is_none() && knob.base != current)
        {
            change["expected"] = json!(previous.unwrap_or(knob.base));
            Some("manual_conflict")
        } else if let Some(entry) = input {
            if !entry.accepts(knob.requested)
                || !entry.accepts(f64::from(current))
                || !entry.accepts(f64::from(knob.base))
            {
                Some(entry.limit())
            } else {
                check(entry)
            }
        } else {
            Some("unsupported_working_control")
        };
        if let Some(entry) = input
            && entry.verified.is_empty()
        {
            change["hardware_verified"] = false.into();
            change["evidence"] = "shared_entry_format_only".into();
        }
        if let Some(reason) = problem {
            change["reason"] = reason.into();
            self.blockers.push(change);
        } else {
            self.pending.push(knob);
            self.edits.push(change);
        }
    }
}
