//! Separate test points for legacy display knobs. These bounds identify
//! the widget. They do not define an input range, a label mapping or a
//! text-entry command. Never test feedback, transport or controller sources.
use super::{Effect, Row, Target, Value, live_knob::Sample, matched};
use crate::h90::profile::{LIVE, ProbeKind};
use std::collections::BTreeMap;

#[cfg(test)]
#[path = "object_grid_tests.rs"]
mod object_grid_tests;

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
        || rule.grid_trial.as_ref().is_some_and(|grid| {
            saved_key != grid.key
                || checked["status"] != "exact"
                || grid_blocker(algorithm, row).is_some()
        })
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

/// A quarter may be a valid trial point even when the initial position
/// isn't on the grid. New isolated trials must be able to request both.
pub(super) fn grid_blocker(algorithm: &str, row: &Row) -> Option<&'static str> {
    let grid = LIVE
        .position_rule(algorithm, row.address[2], &row.name)?
        .grid_trial
        .as_ref()?;
    let step = 1. / f32::from(grid.ticks);
    if row.resolution != Some(step) {
        return Some("position_resolution_mismatch");
    }
    if row.position.is_none_or(|p| (p / step).round() * step != p) {
        return Some("off_grid_start");
    }
    None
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
        .is_none_or(|rule| {
            rule.bounds.is_none() || rule.draft_object.is_some() || rule.grid_trial.is_some()
        })
        || row.position.is_none_or(|p| tested != quarter(p))
        || matched(row, controls).is_none_or(|check| check["status"] != "exact")
}

fn grid_origin(sample: &Sample, grid: &crate::h90::profile::ObjectGrid, label: &str) -> bool {
    sample.object_grid_metadata(grid, label)
        && sample.row.value.to_bits() == 0
        && sample.row.position.map(f32::to_bits) == Some(0)
        && sample.row.display.as_deref() == grid.labels.split(',').next()
}

impl Target {
    // A grid alone grants no saved values. Recheck the two measured
    // endpoints independently of any YAML, including the exact trial
    // position. Neither a displayed label nor an ordinal sets the scalar.
    pub(in crate::h90::install) fn grid_save_label(&self) -> Option<&'static str> {
        let rule = LIVE.position_rule(&self.algorithm, self.address[2], &self.control)?;
        let key = rule.grid_save?;
        let [start, end] = self.points.as_deref()?;
        let first = &start.row;
        let last = &end.row;
        if self.mode != "measured_position"
            || self.address[1] != 6
            || rule.replay_only
            || first.value.to_bits() != self.current.to_bits()
            || first.position.map(f32::to_bits) != self.position.map(f32::to_bits)
            || first.value == last.value
            || first.display == last.display
            || test_point(first.position?, first.resolution?)? != last.position?
            || ![start, end].iter().all(|s| {
                let r = &s.row;
                s.position_shape()
                    && r.widget == 31
                    && r.address == self.address
                    && r.name == self.control
                    && r.object == first.object
                    && r.resolution == first.resolution
                    && [r.min, r.max] == [self.min, self.max]
            })
        {
            return None;
        }
        let verified = match (&rule.grid_trial, &rule.object_grid) {
            (Some(grid), None) => {
                key == grid.key
                    && Some([self.min, self.max]) == rule.bounds
                    && [first, last].iter().all(|r| {
                        r.legacy_position
                            && grid_blocker(&self.algorithm, r).is_none()
                            && linear_start(r)
                    })
            }
            (None, Some(grid)) => {
                // Only the first transition in the complete declared
                // display list was measured. The position is independently
                // stored, not inferred from the scalar or label count.
                self.side == grid.side
                    && first.object == key
                    && grid_origin(start, grid, rule.label)
                    && end.object_grid_metadata(grid, rule.label)
                    && last.value == 1.
                    && last.display.as_deref() == grid.labels.split(',').nth(1)
                    && last.position == Some(1. / f32::from(grid.ticks))
            }
            _ => false,
        };
        verified.then_some(rule.label)
    }
}

// The native comparison already checks every working address, key and
// object against the firmware profile. Here even an unrelated imprecise
// or missing companion on this effect excludes an isolated trial.
fn exact_siblings(name: &str, bank: u32, controls: &[Value], effect: &Effect) -> bool {
    crate::h90::comparison::native_controls::portable_objects(name, effect).is_ok()
        && controls.len() == effect.objects.len()
        && controls.iter().enumerate().all(|(i, row)| {
            row["address"] == serde_json::json!([bank, 6, i])
                && row["status"] == "exact"
                && row["scalar_status"] == "exact"
                && row["working"] == row["saved"]
                && effect
                    .objects
                    .iter()
                    .find(|o| row["key"] == o.name)
                    .is_some_and(|o| {
                        row["linked"].as_object().is_some_and(|linked| {
                            linked.len() + 1 == o.properties.len()
                                && linked
                                    .values()
                                    .all(|v| v["status"] == "exact" && v["saved"] == v["working"])
                        })
                    })
        })
}

impl Trial {
    // Keep a complete return replayable if the pedal reports an unknown
    // label. It confers no permission to repeat the new point.
    pub(in crate::h90::install) fn confirmed_object_grid(&self, measured: &Target) -> Option<bool> {
        let t = &self.target;
        let grid = LIVE
            .position_rule(&t.algorithm, t.address[2], &t.control)?
            .object_grid
            .as_ref()?;
        Some(
            self.standalone
                && !self.replay_only
                && measured.draft_control.is_none()
                && measured.points.as_deref().is_some_and(|[base, point]| {
                    base.row.address == t.address
                        && point.row.address == t.address
                        && grid_origin(base, grid, &t.control)
                        && point.object_grid_metadata(grid, &t.control)
                        && point.row.position == Some(self.position)
                        && point.row.value != base.row.value
                        && point.row.display != base.row.display
                }),
        )
    }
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
    let rule = LIVE.position_rule(algorithm, row.address[2], &row.name)?;
    if let Some(grid) = &rule.object_grid {
        // These two lists describe named widgets, not numeric input. Start
        // only at the exact zero endpoint witnessed in both saved fields.
        if row.address != [u32::from(grid.side == 'B'), 6, rule.index]
            || row.value.to_bits() != 0
            || position.to_bits() != 0
            || row.min.to_bits() != 0
            || row.max != f32::from(grid.maximum)
            || row.default.map(f32::to_bits) != Some(0)
            || row.display.as_deref() != grid.labels.split(',').next()
            || row.resolution != Some(1. / f32::from(grid.ticks))
            || !grid_origin(sample, grid, rule.label)
            || !exact_siblings(algorithm, row.address[0], controls, effect)
        {
            return None;
        }
        return test_point(position, row.resolution?);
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
