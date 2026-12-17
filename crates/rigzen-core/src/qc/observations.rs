//! Read-only descriptions. A label here does not supply an edit conversion.
//! A selector is valid only on an exact native float32 step.
use serde_json::Value;

pub(super) enum Observation {
    Switch(&'static str),
    Selector(&'static str, &'static [&'static str]),
    Mic,
    Raw(&'static str, &'static str),
}

use super::models::{self, Domain};

pub(super) fn choice(value: &Value, choices: &'static [&'static str]) -> Option<&'static str> {
    let raw = value.get("float_value")?.as_f64()? as f32;
    if !(0.0..=1.0).contains(&raw) {
        return None;
    }
    let last = (choices.len() - 1) as f32;
    let step = (raw * last).round();
    (raw == step / last).then_some(())?;
    choices.get(step as usize).copied()
}

pub(super) fn read_only(model: u32, index: usize) -> Option<Observation> {
    let c = models::control(model, index)?;
    Some(match &c.domain {
        Domain::Continuous { .. } => return None,
        Domain::Switch { .. } => Observation::Switch(c.name),
        Domain::Selector { choices, .. } => Observation::Selector(c.name, choices),
        Domain::Mic => Observation::Mic,
        Domain::Native { reason, .. } => Observation::Raw(c.name, reason),
    })
}
