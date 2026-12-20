//! Additional offline fields identified in complete saved/working pairs.
//! Preserve every controller byte. A source identifier here is only an
//! opaque discriminator and cannot be used to construct a new assignment.
use super::*;
use crate::h90::comparison::legacy_knobs;

#[cfg(test)]
#[path = "native_legacy_tests.rs"]
mod tests;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Layout {
    side: char,
    code: u32,
    controllers: BTreeMap<String, Vec<u8>>,
    #[serde(default)]
    preserved_expression: Vec<String>,
    #[serde(default)]
    preserved_switch: Vec<String>,
    #[serde(default)]
    selectors: BTreeMap<String, i32>,
    fields: Keys,
}

static LAYOUTS: LazyLock<BTreeMap<String, Layout>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("native_legacy.json"))
        .expect("invalid H90 legacy edit profiles")
});

const HOT: &str = "alg-hotknob-obj";
const OUTPUT: &str = "alg-out-gain-obj";

/// This Rotary layout has a different algorithm code and modulation
/// controls from the standalone model. Reuse only the shared ranges,
/// and only after validating the entire separate controller layout.
pub(super) fn range(name: &str, label: &str, key: &str) -> Option<Range> {
    if name == "Rotary" {
        let model = BOOK.named(name)?;
        if model.code == LAYOUTS.get(name)?.code
            || !matches!(key, "mmis" | "tone" | "dmod" | "smod")
        {
            return None;
        }
        let field = model
            .controls
            .iter()
            .find(|f| f.name == label && f.key == key)?;
        return Some(Range::Registered(field));
    }
    Some(Range::Display(DISPLAY.get(name)?.controls.get(label)?))
}

fn source(record: &Record) -> Option<u8> {
    let b = &record.data;
    let id = b[4];
    let class = match id {
        0..=2 => 2,
        3..=5 => 5,
        _ => return None,
    };
    let (ok, range) = match record.target.as_str() {
        HOT => (record.kind == 0 && id == 2, 0.0..=1.0),
        OUTPUT => (record.kind == 0 && id == 3, -60.0..=12.0),
        _ => (record.kind == 1, 0.0..=1.0),
    };
    (ok && b[..16] == [0, 0, 3, 0, id, 0, 0, 0, 255, 255, 255, 255, 0, class, 0, 0]
        && b[16..20] == 0_f32.to_le_bytes()
        && b[20..24] == 1_f32.to_le_bytes()
        && b[24..]
            .as_chunks::<4>()
            .0
            .iter()
            .all(|n| range.contains(&f32::from_le_bytes(*n))))
    .then_some(id)
}

pub(super) fn keys(
    name: &str,
    side: char,
    effect: &Effect,
    fields: &Payload,
) -> Option<&'static Keys> {
    let profile = LAYOUTS.get(name)?;
    if profile.side != side
        || profile.code != effect.code
        || fields.get("tsyn")?.as_bool()?
        || !matches!(fields.get("slow_mode")?, Value::Bool(false))
            && fields["slow_mode"].as_f64() != Some(0.)
        || fields.get("brake").is_some_and(|v| v.as_f64() != Some(0.))
    {
        return None;
    }
    let objects = legacy_knobs(name, effect, fields)?;
    for (key, &selector) in &profile.selectors {
        if !objects.contains_key(key.as_str())
            || fields.get(key)?.as_f64()? != f64::from(selector)
            || profile.fields.values().any(|target| target == key)
        {
            return None;
        }
    }
    // A legacy endpoint can remain even after the separate assignment
    // disappears. Require all observed mirrors and never edit their targets.
    let raw = std::str::from_utf8(effect.payload.as_deref()?).ok()?;
    let mirror = |key: &str, suffix: &str| {
        if !objects.contains_key(key) || profile.fields.values().any(|target| target == key) {
            return None;
        }
        let field = format!("{key}_{suffix}");
        number_token(raw, &field).ok()?;
        (0.0..=1.)
            .contains(&fields.get(&field)?.as_f64()?)
            .then_some(())
    };
    for key in &profile.preserved_expression {
        mirror(key, "start_exp")?;
        mirror(key, "end_exp")?;
    }
    for key in &profile.preserved_switch {
        profile.controllers.get(key)?;
        mirror(key, "hot_switch")?;
    }
    let mut expected = BTreeSet::new();
    for (key, ids) in &profile.controllers {
        let target = match key.as_str() {
            HOT => HOT,
            OUTPUT => {
                let PropertyValue::Float(gain) = effect.properties.get(&1)?.scalar else {
                    return None;
                };
                if !(-60.0..=12.0).contains(&gain) {
                    return None;
                }
                OUTPUT
            }
            _ => *objects.get(key.as_str())?,
        };
        for &id in ids {
            if !expected.insert((target, id)) {
                return None;
            }
        }
    }
    for record in &effect.assignments {
        if !expected.remove(&(record.target.as_str(), source(record)?)) {
            return None;
        }
    }
    (expected.is_empty()
        && profile.fields.values().all(|key| {
            objects.contains_key(key.as_str()) && !profile.controllers.contains_key(key)
        }))
    .then_some(&profile.fields)
}
