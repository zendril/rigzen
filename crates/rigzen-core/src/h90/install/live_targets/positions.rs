//! Separate test points for legacy display knobs. These bounds identify
//! the widget. They do not define an input range, a label mapping or a
//! text-entry command. Never test feedback, transport or controller sources.
use super::{Effect, Row, Target, Value, live_knob::Sample, matched};
use crate::h90::profile::{LIVE, ProbeKind};
use std::collections::BTreeMap;

pub(in crate::h90::install) struct Trial {
    pub target: Target,
    pub position: f32,
    pub standalone: bool,
    pub replay_only: bool,
}

// The firmware profile pins the object, saved key and any exact
// widget bounds observed on the original position trials.

pub(super) fn proposal(
    algorithm: &str,
    row: &Row,
    controls: &[Value],
    fields: &BTreeMap<&str, &str>,
) -> Option<f32> {
    let position = row.position?;
    let resolution = row.resolution?;
    let tested = test_point(position, resolution)?;
    let checked = matched(row, controls)?;
    let saved_key = checked["key"].as_str()?;
    let same = same_scalar(checked, row.value)?;
    let rule = LIVE.position_rule(algorithm, row.address[2], &row.name)?;
    if algorithm == "TremoloVerb"
        && row.address[2] == 5
        && (row.object != "tjknobs-knob3"
            || row.value != 200.
            || position != 1.
            || row.display.as_deref() != Some("99"))
    {
        return None;
    }
    if rule.probe != ProbeKind::Legacy
        || rule.draft_object.is_some_and(|obj| obj != row.object)
        || rule
            .bounds
            .is_some_and(|bounds| bounds != [row.min, row.max])
        || row.widget != 31
        || !row.legacy_position
        || !row.float
        || row.tempo
        || !row.object.starts_with("tjknobs-knob")
        || !row.choices.is_empty()
        || !row
            .display
            .as_ref()
            .is_some_and(|s| !s.is_empty() && !s.chars().any(char::is_control))
        || !same
        || !checked["linked"].as_object()?.is_empty()
        || fields.get(saved_key)? != &row.object.as_str()
        || controls.iter().filter(|r| r["key"] == saved_key).count() != 1
    {
        return None;
    }
    linear_start(row).then_some(tested)
}

pub(super) fn same_scalar(checked: &Value, value: f32) -> Option<bool> {
    let saved = checked["saved"].as_f64()?;
    // The comparison independently decodes the original decimal token.
    // A precision match must really round to the identical working bits.
    // Never accept a tolerance or write the rounded number into the file.
    Some(match checked["status"].as_str()? {
        "exact" => saved.to_bits() == f64::from(value).to_bits(),
        "precision" => {
            checked["scalar_status"] == "precision"
                && saved != f64::from(value)
                && (saved as f32).to_bits() == value.to_bits()
        }
        _ => false,
    })
}

pub(super) fn linear_start(row: &Row) -> bool {
    let Some(position) = row.position else {
        return false;
    };
    // Only try a starting point whose two recorded numbers round trip
    // exactly under the legacy linear scale. This is an exclusion test for
    // reversal risk. Neither the request nor the proof uses a derived scalar.
    let span = f64::from(row.max) - f64::from(row.min);
    let low = f64::from(row.min);
    (((f64::from(row.value) - low) / span) as f32).to_bits() == position.to_bits()
        && ((f64::from(position) * span + low) as f32).to_bits() == row.value.to_bits()
}

fn quarter(position: f32) -> f32 {
    if position >= 0.5 { 0.25 } else { 0.75 }
}

fn test_point(position: f32, resolution: f32) -> Option<f32> {
    if !(resolution > 0. && resolution <= 1.) {
        return None;
    }
    let aligned = |p: f32| (p / resolution).round() * resolution == p;
    let original = quarter(position);
    if aligned(original) {
        return Some(original);
    }
    // Discrete native controls may have no exact quarter position. Require
    // the recorded start and the next interior point on the declared grid.
    if !aligned(position) || resolution > 0.25 {
        return None;
    }
    let tick = (position / resolution).round();
    let target = if position >= 0.5 {
        tick - 1.
    } else {
        tick + 1.
    } * resolution;
    (target > 0. && target < 1. && target != position && aligned(target)).then_some(target)
}

// Reuse the other exact quarter only for independent, linear legacy
// widgets on the observed 0–100 scale. The requested position has no
// proposed scalar. Recheck the same grid and both prior observations.
impl Trial {
    pub(in crate::h90::install) fn additional(&self, measured: &Target) -> Option<Self> {
        if self.replay_only
            || self.standalone
            || self.target.points.is_some()
            || self.target.address != measured.address
            || measured.mode != "measured_position"
        {
            return None;
        }
        let rule =
            LIVE.position_rule(&measured.algorithm, measured.address[2], &measured.control)?;
        if rule.probe != ProbeKind::Legacy
            || rule.bounds != Some([0., 100.])
            || rule.replay_only
            || rule.draft_object.is_some()
            || rule.guarded_save.is_some()
            || measured.draft_control != Some(rule.label)
        {
            return None;
        }
        let [base, prior] = measured.points.as_deref()?;
        let start = base.row.position?;
        let step = base.row.resolution?;
        let next = 1. - self.position;
        if self.position != quarter(start)
            || prior.row.position != Some(self.position)
            || step != 0.01
            || next == start
            || (next / step).round() * step != next
            || base.row.value != measured.current
            || measured.position != Some(start)
            || ![base, prior].iter().all(|s| {
                let row = &s.row;
                s.position_shape()
                    && row.legacy_position
                    && row.widget == 31
                    && row.address == measured.address
                    && row.object == base.row.object
                    && row.name == rule.label
                    && row.resolution == Some(step)
                    && [row.min, row.max] == [0., 100.]
                    && linear_start(row)
            })
        {
            return None;
        }
        Some(Self {
            target: measured.clone(),
            position: next,
            standalone: true,
            replay_only: false,
        })
    }
}

pub(super) fn standalone(algorithm: &str, row: &Row, controls: &[Value], tested: f32) -> bool {
    LIVE.position_rule(algorithm, row.address[2], &row.name)
        .is_none_or(|rule| rule.bounds.is_none() || rule.draft_object.is_some())
        || row.position.is_none_or(|p| tested != quarter(p))
        || matched(row, controls).is_none_or(|check| check["status"] != "exact")
}

// Object effects store a second typed value beside their scalar. Confirm
// both from the original file and the clean working sample. Unsynced timing
// must have a real, independently stored subdivision. An absent subdivision
// cannot be treated as zero.
pub(super) fn object(
    algorithm: &str,
    row: &Row,
    controls: &[Value],
    effect: &Effect,
    sample: &Sample,
) -> Option<f32> {
    let checked = matched(row, controls)?;
    let linked = checked["linked"].as_object()?;
    let position = row.position?;
    if row.tempo
        || !row.float
        || !row.choices.is_empty()
        || !crate::h90::comparison::native_controls::object_float(
            algorithm,
            effect,
            row.address[2],
            &row.object,
        )
        || effect.assignments.iter().any(|a| a.target == row.object)
        || !row.object.ends_with("-obj")
        || checked["key"] != row.object
        || checked["status"] != "exact"
        || checked["saved"].as_f64()?.to_bits() != f64::from(row.value).to_bits()
        || controls.iter().filter(|r| r["key"] == row.object).count() != 1
        || linked.len() != 1
        || sample.row.address != row.address
        || sample.row.object != row.object
    {
        return None;
    }
    let mut objects = effect.objects.iter().filter(|o| o.name == row.object);
    let [(0, 1, scalar), (id, kind, word)] = objects.next()?.properties.as_slice() else {
        return None;
    };
    if *scalar != row.value.to_bits() || objects.next().is_some() {
        return None;
    }
    let (label, expected) = match (
        LIVE.position(algorithm, row.address[2], &row.name)?,
        row.widget,
        *id,
        *kind,
    ) {
        (ProbeKind::Object, 31, 1, 1) if *word == position.to_bits() => {
            ("position", f64::from(position))
        }
        (ProbeKind::Time, 42, 2, 3) if *word <= 31 && sample.time_subdivision() == Some(*word) => {
            ("subdivision", f64::from(*word))
        }
        _ => return None,
    };
    let pair = linked.get(label)?;
    if pair["status"] != "exact"
        || pair["saved"].as_f64()? != expected
        || pair["working"].as_f64()? != expected
        || !sample.position_shape()
    {
        return None;
    }
    // A small interior step on the explicitly normalized position axis.
    // Do not infer a scalar, display unit or translation for the test point.
    let ticks = (position * 32.).round();
    Some(if position >= 0.5 {
        (ticks - 1.) / 32.
    } else {
        (ticks + 1.) / 32.
    })
}
