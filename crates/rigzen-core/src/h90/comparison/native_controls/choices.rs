//! Reviewed zero-based integer choices on the supported firmware.
//! The active menu must match in full, including spelling and order.
//! Excludes feedback, controller sources, sync, transport and dependent modes.
use super::{Kind, PROFILES, Profiles};
use crate::h90::profile::LIVE;

impl Profiles {
    pub(in crate::h90) fn menu_object(&self, algorithm: &str, index: u32) -> Option<&str> {
        match (algorithm, index) {
            ("Spring", 4) => Some("styp-obj"),
            ("Spring", 9) => Some("trpp-obj"),
            _ => {
                let knob = self.effects.get(algorithm)?.controls.get(index as usize)?;
                // Legacy integer knobs store an ordinal in the algorithm JSON.
                // Never infer the saved key by stripping a suffix from an object.
                let saved = match (algorithm, index) {
                    ("Diatonic" | "Quadravox", 8) => "Quant",
                    ("MicroPitch", 6) => "shape",
                    ("Sculpt", 11) => "stereo_mode",
                    _ => &knob.object,
                };
                (knob.kind == Kind::Integer && knob.saved.as_deref() == Some(saved))
                    .then_some(knob.object.as_str())
            }
        }
    }
}

pub(in crate::h90) fn menu(
    algorithm: &str,
    index: u32,
    object: &str,
    label: &str,
) -> Option<&'static str> {
    if PROFILES.menu_object(algorithm, index)? != object {
        return None;
    }
    LIVE.menu(algorithm, index, label)
}

/// Saved object effects use the same reviewed ordinals. A library caller
/// still has to prove the directory, saved type and absence of a mapping.
pub(in crate::h90) fn object_menus(
    algorithm: &str,
    code: u32,
) -> impl Iterator<Item = (&'static str, &'static str, &'static str)> + '_ {
    LIVE.menus.iter().filter_map(move |m| {
        let (name, i, label, options) = (m.algorithm, m.index, m.label, m.choices);
        if m.exercise_only
            || name != algorithm
            || PROFILES.version != 1
            || PROFILES.firmware != crate::firmware::H90
        {
            return None;
        }
        let layout = PROFILES.effects.get(name)?;
        if layout.code != code || layout.product.is_some() || layout.version.is_some() {
            return None;
        }
        let key = layout.controls.get(i as usize)?.object.as_str();
        (menu(name, i, key, label) == Some(options)).then_some((label, key, options))
    })
}

#[test]
fn registered_menus_bind_unique_integer_controls_and_ordered_labels() {
    let mut addresses = std::collections::BTreeSet::new();
    assert_eq!(LIVE.menus.iter().filter(|m| !m.exercise_only).count(), 82);
    for m in &LIVE.menus {
        let (name, i, label, labels) = (m.algorithm, m.index, m.label, m.choices);
        let object = match (name, i) {
            ("Spring", 4) => "styp-obj",
            ("Spring", 9) => "trpp-obj",
            _ => &PROFILES.effects[name].controls[i as usize].object,
        };
        assert!(addresses.insert((name, i)));
        assert_eq!(menu(name, i, object, label), Some(labels));
        assert_eq!(menu(name, i, "wrong", label), None);
        let values = labels.split(',').collect::<std::collections::BTreeSet<_>>();
        assert!((2..=31).contains(&values.len()));
        assert_eq!(values.len(), labels.split(',').count());
        assert!(!values.contains(""));
    }
}
