//! Full-size CorOS 4.1.0 parametric block gains. The range symbols
//! refer to a linear dB scale (neutral at 0.5), with 241 display values.
//! Editor anchors include -1.4 dB at 0.4417 and -5 dB at 0.2901.
//! Independent QC Mini 4.1.1 audio calibration found ±12 dB endpoints.
//! The same symbols also appear in a separate output EQ.
use super::super::{super::Parameter, domain::Curve};
use super::{Domain, RULES, Spec};

#[cfg(test)]
mod tests;

const BAND_FIELDS: usize = 5;

pub(super) fn band_gain(id: u32, index: usize) -> bool {
    index.is_multiple_of(BAND_FIELDS)
        && RULES
            .parametric_eq
            .models
            .iter()
            .any(|m| m.id == id && index / BAND_FIELDS < m.bands)
}

pub(super) fn layout(id: u32, spec: &Spec<'_>, parameters: usize) -> bool {
    spec.category == 4
        && spec.plugins.is_empty()
        && RULES
            .parametric_eq
            .models
            .iter()
            .any(|m| m.id == id && m.name == spec.name && parameters == m.bands * BAND_FIELDS + 1)
}

// Callers use only addresses admitted by the resolved model spec.
pub(super) fn numeric_domain(id: u32, index: usize, p: &Parameter) -> Option<Domain<'_>> {
    if !band_gain(id, index) {
        return Domain::parse(p);
    }
    let eq = &RULES.parametric_eq;
    let steps = eq.steps.to_string();
    let exact = [
        ("min", eq.min_symbol),
        ("max", eq.max_symbol),
        ("units", "dB"),
        ("steps", steps.as_str()),
    ];
    if p.replace.is_some()
        || p.kind != "float"
        || p.name != format!("{} GAIN", index / BAND_FIELDS + 1)
        || p.default.as_deref()?.parse::<f64>().ok()? != 0.
        || p.fields.len() != exact.len()
        || !exact
            .iter()
            .all(|&(k, v)| p.fields.get(k).is_some_and(|s| s == v))
    {
        return None;
    }
    Some(Domain::Continuous {
        min: eq.min_db,
        max: eq.max_db,
        unit: "dB",
        steps: Some(eq.steps),
        increment: Some(eq.increment_db),
        integer: false,
        curve: Curve::Power { skew: 1. },
    })
}

impl super::Trial {
    pub(in crate::qc) fn has_band_gains(&self) -> bool {
        self.probes.iter().any(|p| band_gain(self.id, p.index))
    }
}
