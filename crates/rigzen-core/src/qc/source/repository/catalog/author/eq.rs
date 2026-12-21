//! Full-size CorOS 4.1.0 parametric block gains. The range symbols
//! refer to a linear dB scale (neutral at 0.5), with 241 display values.
//! Editor anchors include -1.4 dB at 0.4417 and -5 dB at 0.2901.
//! Independent QC Mini 4.1.1 audio calibration found ±12 dB endpoints.
//! The same symbols also appear in a separate output EQ.
use super::super::{super::Parameter, domain::Curve};
use super::{Domain, Spec};

#[cfg(test)]
mod tests;

pub(super) fn band_gain(id: u32, index: usize) -> bool {
    index.is_multiple_of(5) && matches!((id, index), (4000, 0..=35) | (4001, 0..=10))
}

pub(super) fn layout(id: u32, spec: &Spec<'_>, parameters: usize) -> bool {
    spec.category == 4
        && spec.plugins.is_empty()
        && matches!(
            (id, spec.name, parameters),
            (4000, "Parametric-8", 41) | (4001, "Parametric-3", 16)
        )
}

// Callers use only addresses admitted by the resolved model spec.
pub(super) fn numeric_domain(id: u32, index: usize, p: &Parameter) -> Option<Domain<'_>> {
    if !band_gain(id, index) {
        return Domain::parse(p);
    }
    let exact = [
        ("min", "MIN_EQ_DB"),
        ("max", "MAX_EQ_DB"),
        ("units", "dB"),
        ("steps", "241"),
    ];
    if p.replace.is_some()
        || p.kind != "float"
        || p.name != format!("{} GAIN", index / 5 + 1)
        || p.default.as_deref()?.parse::<f64>().ok()? != 0.
        || p.fields.len() != exact.len()
        || !exact
            .iter()
            .all(|&(k, v)| p.fields.get(k).is_some_and(|s| s == v))
    {
        return None;
    }
    Some(Domain::Continuous {
        min: -12.,
        max: 12.,
        unit: "dB",
        steps: Some(241),
        increment: Some(0.1),
        integer: false,
        curve: Curve::Power { skew: 1. },
    })
}

impl super::Trial {
    pub(in crate::qc) fn has_band_gains(&self) -> bool {
        self.probes.iter().any(|p| band_gain(self.id, p.index))
    }
}
