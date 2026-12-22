//! Independently typed objects whose working domain is more specific
//! than the generic display description. No taper is inferred here.
use super::*;

pub(super) fn point(points: &[(f32, f32); 2], value: f32) -> Option<f32> {
    points
        .iter()
        .find_map(|&(v, p)| (v.to_bits() == value.to_bits()).then_some(p))
}

impl Effect {
    /// Exact working points from reversible exercises. Accept neither an
    /// interpolated position nor an unpaired scalar on these four layouts.
    pub(in crate::h90) fn save_points(name: &str, key: &str) -> Option<[(f32, f32); 2]> {
        let Profile::Objects { position_pairs, .. } = PROFILES.get(name)? else {
            return None;
        };
        position_pairs.get(key).copied()
    }
}

fn one<'a>(
    effect: &'a Effect,
    directory: &BTreeSet<&str>,
    key: &str,
) -> Option<&'a [(u32, u8, u32)]> {
    if !directory.contains(key) || effect.assignments.iter().any(|r| r.target == key) {
        return None;
    }
    let mut rows = effect.objects.iter().filter(|r| r.name == key);
    let first = rows.next()?;
    rows.next().is_none().then_some(&first.properties)
}

pub(super) fn reviewed_object(
    name: &str,
    index: u32,
    key: &'static str,
    effect: &Effect,
    directory: &BTreeSet<&str>,
) -> Option<(&'static str, Control)> {
    let (_, _, label, widget, min, max, unit) = crate::h90::install::numeric_domain(name, index)?;
    let props = one(effect, directory, key)?;
    let (original, range, encoding) = if let Some(points) = Effect::save_points(name, key) {
        let &[(0, 1, bits), (1, 1, position)] = props else {
            return None;
        };
        let original = f32::from_bits(bits);
        if widget != 31
            || !points.iter().all(|p| (min..=max).contains(&p.0))
            || point(&points, original)?.to_bits() != position
        {
            return None;
        }
        (
            original,
            Range::Points(points.map(|(v, _)| v), unit),
            Encoding::Positioned(points),
        )
    } else {
        let &[(0, 1, bits)] = props else {
            return None;
        };
        let original = f32::from_bits(bits);
        if widget != 1 || !(min..=max).contains(&original) {
            return None;
        }
        (
            original,
            Range::Observed {
                min: min.into(),
                max: max.into(),
                unit,
                whole: false,
            },
            Encoding::Object,
        )
    };
    Some((
        label,
        Control {
            key,
            range,
            original,
            encoding,
            tempo_sync: false,
            requires: None,
        },
    ))
}

pub(super) fn trigger_mode(effect: &Effect, directory: &BTreeSet<&str>) -> Option<Control> {
    const KEY: &str = "TRIGMODE-obj";
    let &[(0, 3, index @ 0..=1)] = one(effect, directory, KEY)? else {
        return None;
    };
    for k in ["CHANCE-obj", "ENVSENS-obj"] {
        let &[(0, 1, bits)] = one(effect, directory, k)? else {
            return None;
        };
        if !(0.0..=100.0).contains(&f32::from_bits(bits)) {
            return None;
        }
    }
    Some(Control {
        key: KEY,
        range: Range::Menu("Chance,Envelope"),
        original: index as f32,
        encoding: Encoding::ObjectInteger,
        tempo_sync: false,
        requires: None,
    })
}

// Even-Vibe has no object groups in the directory on this firmware.
// Require all seven saved objects, the one speed assignment, and the
// matched raw domains. Never create a directory from a partial effect.
pub(super) fn even_vibe(side: char, effect: &Effect) -> Option<Controls> {
    let name = "Even-Vibe";
    let Profile::Objects { independent, .. } = PROFILES.get(name)? else {
        return None;
    };
    let [assignment] = effect.assignments.as_slice() else {
        return None;
    };
    if side != 'B'
        || effect.code != 0
        || tempo_mode(effect)?
        || effect.objects.len() != 7
        || assignment.target != "speed-obj"
        || legacy::source(assignment) != Some(2)
        || independent.len() != 6
    {
        return None;
    }
    let speed = effect.objects.iter().find(|o| o.name == "speed-obj")?;
    if !matches!(speed.properties.as_slice(), [(0, 1, _), (2, 3, _)]) {
        return None;
    }
    for (index, key) in [
        "mix-obj",
        "speed-obj",
        "intensity-obj",
        "Width-obj",
        "EnvSpeed-obj",
        "EnvInten-obj",
        "softclip-obj",
    ]
    .into_iter()
    .enumerate()
    {
        if index != 1 && independent.get(key) != Some(&(index as u32)) {
            return None;
        }
    }
    let directory = independent.keys().map(String::as_str).collect();
    independent
        .iter()
        .map(|(key, &index)| reviewed_object(name, index, key, effect, &directory))
        .collect()
}
