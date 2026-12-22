//! Live numeric domains. Each row extends the corresponding native
//! controls profile (which binds the object, saved key, type and version).
//! The active widget, bounds and label must agree as well. Exclude
//! assignment sources, transport, feedback and mode controls.

use super::Row;

use crate::h90::profile::LIVE;

type Domain = (&'static str, u32, &'static str, u32, f32, f32, &'static str);

/// The native writer has its own allowlist. Reuse these units and bounds
/// only after it has identified the exact saved layout and group-six index.
pub(in crate::h90) fn numeric_domain(algorithm: &str, index: u32) -> Option<Domain> {
    let d = LIVE.numeric(algorithm, index)?;
    Some((
        d.algorithm,
        d.index,
        d.label,
        d.widget,
        d.min,
        d.max,
        d.unit,
    ))
}

pub(super) fn unit(algorithm: &str, row: &Row) -> Option<&'static str> {
    let d = LIVE.numeric(algorithm, row.address[2])?;
    ((d.label, d.widget, d.min, d.max) == (row.name.as_str(), row.widget, row.min, row.max))
        .then_some(d.unit)
}

/// Only the declared whole-number range of these direct floats is usable.
pub(super) fn step(algorithm: &str, row: &Row) -> Option<f64> {
    let d = LIVE.numeric(algorithm, row.address[2])?;
    (row.widget == d.widget).then_some(f64::from(d.step?))
}

pub(super) fn choice(algorithm: &str, row: &Row) -> bool {
    row.widget == 19
        && row.resolution == Some(1.)
        && row.position.is_none()
        && !row.float
        && row.min == 0.
        && row.value.fract() == 0.
        && row.max + 1. == row.choices.len() as f32
        && crate::h90::comparison::menu(algorithm, row.address[2], &row.object, &row.name)
            .is_some_and(|labels| labels.split(',').eq(row.choices.iter().map(String::as_str)))
}

#[test]
fn domains_are_unique_finite_and_in_bounds() {
    let mut addresses = std::collections::BTreeSet::new();
    let mut labels = std::collections::BTreeSet::new();
    assert_eq!(LIVE.domains.len(), 365);
    assert_eq!(LIVE.domains.iter().filter(|d| d.step.is_some()).count(), 6);
    for d in &LIVE.domains {
        let (name, index, label, widget, min, max, unit) =
            numeric_domain(d.algorithm, d.index).unwrap();
        assert!(addresses.insert((name, index)));
        assert!(labels.insert((name, label)));
        assert!(!unit.is_empty() && !name.is_empty() && !label.is_empty());
        assert!(index <= 35 && matches!(widget, 1 | 31));
        assert!(-2410.0 <= min && min < max && max <= 12000.0);
    }
}
