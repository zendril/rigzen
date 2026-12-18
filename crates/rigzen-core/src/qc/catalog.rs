//! Selected CorOS 4.1 model controls with known display conversions.
//! Raw values remain authoritative. A knob scale is not a measured gain.
use serde::Serialize;

#[cfg(test)]
mod tests;

/// A scale borrowed from the reviewed profile. Each table entry is
/// [display value, normalized float]. A table replaces the skew formula.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Scale<'a> {
    pub name: &'static str,
    pub unit: &'static str,
    pub min: f64,
    pub max: f64,
    pub skew: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linear_points: Option<&'a [[f64; 2]]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step_size: Option<f64>,
}

pub type Range = Scale<'static>;

fn on_step(min: f64, step: f64, value: f64) -> bool {
    let n = ((value - min) / step).round();
    // Account for arithmetic on decimal increments such as 0.1 dB. This
    // checks the request only. Never snap the value or compare readbacks
    // with this tolerance.
    let error = (step.mul_add(n, min) - value).abs();
    let tolerance = 4.0 * f64::EPSILON * min.abs().max(value.abs()).max(step);
    n.is_finite() && error <= tolerance && error < step / 2.
}

fn interpolate(points: &[[f64; 2]], input: f64, axis: usize) -> Option<f64> {
    let other = 1 - axis;
    let i = points.partition_point(|p| p[axis] < input);
    let right = points.get(i)?;
    if right[axis] == input {
        return Some(right[other]);
    }
    let left = points.get(i.checked_sub(1)?)?;
    let fraction = (input - left[axis]) / (right[axis] - left[axis]);
    Some(left[other] + fraction * (right[other] - left[other]))
}

impl Scale<'_> {
    pub(super) fn valid(&self) -> bool {
        let span = self.max - self.min;
        if self.unit.is_empty()
            || self.unit.trim() != self.unit
            || !span.is_finite()
            || span <= 0.
            || !self.skew.is_finite()
            || self.skew <= 0.
            || !self.skew.recip().is_finite()
        {
            return false;
        }
        if let Some(step) = self.step_size
            && !(step.is_finite() && step > 0. && step <= span && on_step(self.min, step, self.max))
        {
            return false;
        }
        self.linear_points.is_none_or(|points| {
            self.skew == 1.
                && points.len() >= 2
                && points[0][0] == self.min
                && points[points.len() - 1][0] == self.max
                && points.iter().all(|p| (0.0..=1.).contains(&p[1]))
                && points
                    .windows(2)
                    .all(|p| p[0][0] < p[1][0] && p[0][1] < p[1][1])
        })
    }

    /// Check an authored value after resolving the scene and mode. UI
    /// counts alone are not step sizes. Conversion below must also work
    /// for untouched observed floats that are off the authoring grid.
    pub fn accepts(&self, value: f64, unit: &str) -> bool {
        self.valid()
            && unit == self.unit
            && (self.min..=self.max).contains(&value)
            && self
                .step_size
                .is_none_or(|step| on_step(self.min, step, value))
    }

    pub fn normalize(&self, value: f64) -> Option<f64> {
        if !self.valid() || !(self.min..=self.max).contains(&value) {
            return None;
        }
        if let Some(points) = self.linear_points {
            return interpolate(points, value, 0);
        }
        Some(((value - self.min) / (self.max - self.min)).powf(self.skew))
    }

    pub fn display(&self, raw: f64) -> Option<f64> {
        if !self.valid() || !(0.0..=1.0).contains(&raw) {
            return None;
        }
        if let Some(points) = self.linear_points {
            return interpolate(points, raw, 1);
        }
        if raw == 1. {
            return Some(self.max);
        }
        Some(self.min + (self.max - self.min) * raw.powf(self.skew.recip()))
    }
}

pub(crate) use super::models::constant;
use super::models::{self, Domain};

/// Historical archives exclude models and controls added later.
pub(super) fn original_model_name(id: u32) -> Option<&'static str> {
    models::model(id).filter(|m| m.legacy).map(|m| m.name)
}
pub(super) fn original_range(id: u32, index: usize) -> Option<Range> {
    original_model_name(id)?;
    let c = models::control(id, index)?;
    if matches!(c.domain, Domain::Continuous { extended: true, .. }) {
        return None;
    }
    c.range()
}
pub fn model_name(id: u32) -> Option<&'static str> {
    Some(models::model(id)?.name)
}
pub fn range(id: u32, index: usize) -> Option<Range> {
    models::control(id, index)?.range()
}

/// Return the reviewed metadata. A catalog never grants permission to transmit.
pub fn registry() -> serde_json::Value {
    models::registry()
}
