//! Replace one or more already identified assignment records. Both the
//! header and the normalized payload fields must agree before and after
//! the change. The caller cannot add, retarget, remove or reorder records.
use super::*;
use crate::h90::{
    Buffer, builder::Assignment as Record, edit::number_token, models::Target as Binding,
};

#[cfg(test)]
#[path = "native_assignment_tests.rs"]
mod tests;

struct Editable {
    target: &'static Binding,
    index: usize,
    old: Assignment,
}

// These legacy payloads have ten numbered knobs, but no standalone
// authoring model. Limit changes to reviewed targets on their original
// side, backed by both an exact assignment record and its JSON mirrors.
type Candidate = (&'static str, &'static Binding);
type Supplement = (&'static str, &'static str, Binding);
static SUPPLEMENTAL: std::sync::LazyLock<Vec<Supplement>> =
    std::sync::LazyLock::new(|| crate::h90::profile::active("assignments"));

pub(super) fn validate_profile(input: Sections<'_>, catalog: &Catalog) -> Result<()> {
    let extra = input.read::<Vec<Supplement>>("assignments")?;
    ensure!(!extra.is_empty(), "empty supplemental H90 assignments");
    let mut targets = BTreeSet::new();
    let mut labels = BTreeSet::new();
    for (name, label, target) in extra {
        let layout = catalog
            .native
            .effects
            .get(name)
            .context("unknown H90 assignment layout")?;
        ensure!(
            catalog.book.named(name).is_none()
                && layout.product.is_some()
                && targets.insert((name, target.knob))
                && labels.insert((name, label))
                && crate::h90::profile::text(label)
                && target.sides == ['A']
                && target.editable_cc.is_empty()
                && target.variation.is_none()
                && matches!(target.kind, Kind::HotSwitch | Kind::Expression)
                && layout.knob(target.knob, target.key),
            "invalid H90 supplemental assignment {name}.{label}"
        );
    }
    Ok(())
}

fn candidates(
    name: &str,
    side: char,
    effect: &Effect,
    fields: &serde_json::Map<String, Value>,
) -> Option<Vec<Candidate>> {
    if BOOK.named(name).is_some() {
        let model = native_edit::registered(name, effect, fields)?;
        native_edit::registered_targets(model, side, effect)?;
        return model
            .mappings
            .iter()
            .filter(|m| m.sides.contains(&side))
            .map(|target| Some((model.control_by_name(target.key).ok()?.name, target)))
            .collect();
    }
    if effect.properties.get(&4)?.scalar != PropertyValue::Integer(0)
        || fields.get("tsyn")?.as_bool()?
        || fields.values().any(|v| v.is_array() || v.is_object())
    {
        return None;
    }
    let objects = crate::h90::comparison::legacy_knobs(name, effect, fields)?;
    let mut result = Vec::new();
    for (algorithm, label, target) in SUPPLEMENTAL.iter() {
        if *algorithm == name
            && target.sides.contains(&side)
            && *objects.get(target.key)? == format!("tjknobs-knob{}", target.knob)
        {
            result.push((*label, target));
        }
    }
    Some(result)
}

impl Editable {
    fn describe(&self) -> Value {
        let mut info = json!({"kind":self.target.kind(),"normalized_endpoints":[0,1],
            "replace_only":true,"working_write":false});
        match self.target.kind {
            Kind::HotSwitch => info["hot_switch"] = json!(2),
            Kind::Midi => info["allowed_cc"] = json!(self.target.editable_cc),
            Kind::Expression => (),
        }
        info
    }

    fn alternate(&self) -> Value {
        match self.old {
            Assignment::Hot { end, .. } => {
                json!({"hot_switch":2,"end":if end==0.25 {0.75} else {0.25}})
            }
            Assignment::Pedal { expression } => {
                json!({"expression":if expression==[1.,0.] {[0.,1.]} else {[1.,0.]}})
            }
            Assignment::Cc { midi_cc, .. } => {
                json!({"midi_cc":self.target.editable_cc.iter().find(|&&cc| cc!=midi_cc).copied().unwrap_or(midi_cc),"range":[0.25,0.75]})
            }
        }
    }
}

fn endpoints(key: &str, value: &Assignment) -> Vec<(String, f32)> {
    match *value {
        Assignment::Hot { end, .. } => vec![(format!("{key}_hot_switch"), end as f32)],
        Assignment::Pedal {
            expression: [start, end],
        } => vec![
            (format!("{key}_start_exp"), start as f32),
            (format!("{key}_end_exp"), end as f32),
        ],
        Assignment::Cc { .. } => Vec::new(),
    }
}

fn existing(row: &Record, kind: Kind) -> Assignment {
    let read = |i| f64::from(f32::from_le_bytes(row.data[i..i + 4].try_into().unwrap()));
    let range = [read(24), read(28)];
    match kind {
        Kind::HotSwitch => Assignment::Hot {
            hot_switch: 2,
            end: range[1],
        },
        Kind::Expression => Assignment::Pedal { expression: range },
        Kind::Midi => Assignment::Cc {
            midi_cc: row.data[2],
            range,
        },
    }
}

fn editable(name: &str, side: char, effect: &Effect) -> Option<BTreeMap<&'static str, Editable>> {
    let raw = effect.payload.as_deref()?;
    let fields = Buffer::algorithm(raw).ok()?;
    let targets = candidates(name, side, effect, &fields)?;
    let raw = std::str::from_utf8(raw).ok()?;
    let mut result = BTreeMap::new();
    for (label, target) in targets {
        let name = format!("tjknobs-knob{}", target.knob);
        let mut records = effect
            .assignments
            .iter()
            .enumerate()
            .filter(|(_, r)| r.target == name);
        let Some((index, row)) = records.next() else {
            continue;
        };
        if records.next().is_some() {
            continue;
        }
        let old = existing(row, target.kind);
        let key = target.key;
        // The destination must itself be the unique, literal native key.
        // Assignment endpoints alone cannot establish a continuous knob.
        if !fields.get(key).is_some_and(Value::is_f64) || number_token(raw, key).is_err() {
            continue;
        }
        let Ok(mapping) = old.resolve_binding(target, side) else {
            continue;
        };
        if Record::from_mapping(&mapping).ok()? != *row {
            continue;
        }
        let prefix = format!("{key}_");
        let expected = endpoints(key, &old);
        if fields.keys().filter(|k| k.starts_with(&prefix)).count() != expected.len()
            || expected.iter().any(|(k, v)| {
                number_token(raw, k).is_err()
                    || !fields.get(k).and_then(Value::as_f64).is_some_and(|n| {
                        (0.0..=1.).contains(&n) && n as f32 == *v && (n == 0. || *v != 0.)
                    })
            })
        {
            continue;
        }
        result.insert(label, Editable { target, index, old });
    }
    Some(result)
}

impl Effect {
    /// A matching record alone cannot identify a controller. Reuse the
    /// draft's full target and endpoint checks for read-only discovery.
    pub(in crate::h90) fn verified_assignments(
        &self,
        name: &str,
        side: char,
    ) -> BTreeMap<&str, Value> {
        editable(name, side, self).unwrap_or_default().into_iter().map(|(label, item)| {
            (self.assignments[item.index].target.as_str(),json!({
                "control":label,"kind":item.target.kind(),"current":item.old,"working_write":false
            }))
        }).collect()
    }
}

pub(super) fn available(name: &str, example: &Example) -> Value {
    Value::Object(
        editable(name, example.reference.side, &example.effect)
            .unwrap_or_default()
            .into_iter()
            .map(|(label, item)| (label.into(), item.describe()))
            .collect(),
    )
}

pub(super) fn replace(effect: &mut Effect, side: char, bank: &Bank) -> Result<()> {
    let Some(overrides) = &bank.assignments else {
        return Ok(());
    };
    ensure!(
        !overrides.is_empty(),
        "expected at least one native H90 assignment"
    );
    let models = editable(&bank.algorithm, side, effect)
        .context("no verified assignments on this H90 library reference")?;
    let mut revised = effect.clone();
    for (label, value) in overrides {
        let slot = models.get(label.as_str()).with_context(|| {
            format!(
                "no unique matching H90 assignment at {side}.{label}. Check editable_assignments"
            )
        })?;
        let key = slot.target.key;
        let mapping = value.resolve_binding(slot.target, side)?;
        let encoded = Record::from_mapping(&mapping)?;
        if encoded == effect.assignments[slot.index] {
            continue;
        }
        revised.assignments[slot.index] = encoded;
        let raw = revised
            .payload
            .as_mut()
            .context("missing H90 assignment fields")?;
        for ((key, old), (_, next)) in endpoints(key, &slot.old)
            .into_iter()
            .zip(endpoints(key, value))
        {
            if old != next {
                let current = Buffer::algorithm(raw)?;
                let number = if current[&key].is_i64() && next.fract() == 0. {
                    json!(next as i32)
                } else {
                    json!(f64::from(next))
                };
                native_edit::replace_number(raw, &key, number)?;
            }
        }
    }
    let checked =
        editable(&bank.algorithm, side, &revised).context("unverified revised H90 assignments")?;
    ensure!(
        checked.keys().eq(models.keys()),
        "H90 assignment readback mismatch"
    );
    *effect = revised;
    Ok(())
}

pub(super) fn regression(lib: &NativeLibrary) -> Result<Value> {
    let mut covered = BTreeSet::new();
    let mut kinds = BTreeSet::new();
    for (name, examples) in &lib.examples {
        for example in examples {
            let side = example.reference.side;
            let i = usize::from(side == 'B');
            let Some(options) = editable(name, side, &example.effect) else {
                continue;
            };
            for (label, item) in options {
                if !covered.insert((name, side, label)) {
                    continue;
                }
                let base = native_edit::example_draft(lib, name, example)?;
                let edit = [Adjustment {
                    at: format!("{}.assignments", side.to_ascii_lowercase()),
                    control: label.into(),
                    value: item.alternate(),
                    scene: None,
                }];
                let apply = |draft: &NativeDraft, edits: &[Adjustment]| {
                    lib.compile(
                        draft.report["yaml"]
                            .as_str()
                            .context("missing H90 draft")?
                            .as_bytes(),
                        Some(edits),
                    )
                };
                let revised = apply(&base, &edit)?;
                let repeated = apply(&revised, &edit)?;
                let mut reverse = edit;
                reverse[0].value = serde_json::to_value(item.old)?;
                let reverted = apply(&revised, &reverse)?;
                ensure!(
                    revised.report["changed_assignments"][i] == 1
                        && revised.program.effects[1 - i] == base.program.effects[1 - i]
                        && repeated.program == revised.program
                        && repeated.report["native_changed"] == false
                        && reverted.program == base.program,
                    "unexpected native H90 assignment revision"
                );
                kinds.insert(item.target.kind());
            }
        }
    }
    Ok(
        json!({"targets":covered.len(),"kinds":kinds,"unchanged_repeats":covered.len(),
        "exact_reversals":covered.len(),"device_writes":0,"hardware_verified":false}),
    )
}
