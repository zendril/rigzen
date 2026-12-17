//! Selected CorOS 4.1 model controls with known display conversions.
//! Raw values remain authoritative. A knob scale is not a measured gain.
use serde::Serialize;

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Range {
    pub name: &'static str,
    pub unit: &'static str,
    pub min: f64,
    pub max: f64,
    pub skew: f64,
}

impl Range {
    pub fn normalize(&self, value: f64) -> Option<f64> {
        (self.min..=self.max)
            .contains(&value)
            .then(|| ((value - self.min) / (self.max - self.min)).powf(self.skew))
    }
    pub fn display(&self, raw: f64) -> Option<f64> {
        (0.0..=1.0)
            .contains(&raw)
            .then(|| self.min + (self.max - self.min) * raw.powf(self.skew.recip()))
    }
}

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
