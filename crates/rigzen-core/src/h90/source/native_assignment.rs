//! Explicit native controller edits on the pinned library effect. Check
//! every target and endpoint against the original, preserve the order of
//! surviving records and decode the complete revised assignment list.
use super::*;
use crate::h90::{
    Buffer, builder::Assignment as Record, edit::number_token, models::Target as Binding,
};

#[path = "assignment_layout.rs"]
mod layout;
#[path = "assignment_objects.rs"]
mod objects;
pub(super) use layout::revise;
#[path = "portable_assignment.rs"]
mod independent;
pub(super) use independent::{controller_assignments, revise_file};

#[cfg(test)]
#[path = "native_assignment_tests.rs"]
mod tests;

#[derive(Clone, Copy, Default, Serialize)]
pub(super) struct Changes {
    pub preserved: usize,
    replaced: usize,
    added: usize,
    removed: usize,
}

impl Changes {
    pub(super) fn total(self) -> usize {
        self.replaced + self.added + self.removed
    }

    pub(super) fn structural(self) -> bool {
        self.added != 0 || self.removed != 0
    }
}

// Only unique targets can change. Compare complete records so removal in
// the middle of a vector cannot misclassify any subsequent controllers.
pub(super) fn changes(before: &Effect, after: &Effect) -> Changes {
    let mut result = Changes::default();
    for prior in &before.assignments {
        if after.assignments.contains(prior) {
            result.preserved += 1;
        } else if after.assignments.iter().any(|r| r.target == prior.target) {
            result.replaced += 1;
        } else {
            result.removed += 1;
        }
    }
    result.added = after
        .assignments
        .iter()
        .filter(|row| !before.assignments.iter().any(|r| r.target == row.target))
        .count();
    result
}

struct Editable {
    target: &'static Binding,
    index: usize,
    old: Assignment,
}

// These legacy payloads have ten numbered knobs, but no standalone
// authoring model. Limit changes to reviewed targets on their original
// side, backed by both an exact assignment record and its JSON mirrors.
type Candidate = (&'static str, &'static Binding);
#[derive(Deserialize)]
#[serde(untagged, bound(deserialize = "'de: 'static"))]
enum Rule {
    Known(Binding),
    Existing(layout::Bound),
    Object(objects::Bound),
}

type Supplement = (&'static str, &'static str, Rule);
static RULES: std::sync::LazyLock<Vec<Supplement>> =
    std::sync::LazyLock::new(|| crate::h90::profile::active("assignments"));

fn supplemental() -> impl Iterator<Item = (&'static str, &'static str, &'static Binding)> {
    RULES.iter().filter_map(|(name, label, rule)| {
        let Rule::Known(target) = rule else {
            return None;
        };
        Some((*name, *label, target))
    })
}

pub(super) fn validate_profile(input: Sections<'_>, catalog: &Catalog) -> Result<()> {
    let extra = input.read::<Vec<Supplement>>("assignments")?;
    ensure!(!extra.is_empty(), "empty supplemental H90 assignments");
    // These operations rely on a reviewed saved layout and controller
    // evidence, beyond the numeric bounds or a matching object label.
    let reviewed: Vec<Value> = serde_json::from_str(include_str!("assignments.json"))?;
    let original: Value =
        serde_json::from_str(include_str!("../comparison/native_controls/profiles.json"))?;
    let native: Value = input.read("native_profiles")?;
    let original_legacy: Value = serde_json::from_str(include_str!("native_legacy.json"))?;
    let layouts: Value = input.read("native_legacy")?;
    for row in input.read::<Vec<Value>>("assignments")? {
        let raw = row[2].get("raw").is_some();
        if raw || row[2].get("object").is_some() {
            let name = row[0].as_str().context("missing H90 assignment name")?;
            ensure!(
                reviewed.contains(&row)
                    && native["effects"][name] == original["effects"][name]
                    && (!raw || layouts[name] == original_legacy[name]),
                "unreviewed H90 assignment profile for {name}"
            );
        }
    }
    let mut targets = BTreeSet::new();
    let mut labels = BTreeSet::new();
    for (name, label, rule) in extra {
        let layout = catalog
            .native
            .effects
            .get(name)
            .context("unknown H90 assignment layout")?;
        ensure!(
            layout.product.is_some() != matches!(rule, Rule::Object(_))
                && labels.insert((name, label))
                && crate::h90::profile::text(label),
            "invalid or duplicate H90 assignment {name}.{label}"
        );
        let target = match rule {
            Rule::Known(t) => t,
            Rule::Object(binding) => {
                binding.validate(layout, name, label)?;
                ensure!(
                    targets.insert((name, binding.object)),
                    "duplicate H90 mapped object {name}.{label}"
                );
                continue;
            }
            Rule::Existing(binding) => {
                binding.validate(&layouts[name], layout, name, label)?;
                ensure!(
                    targets.insert((name, binding.key)),
                    "duplicate H90 mapped knob {name}.{label}"
                );
                continue;
            }
        };
        ensure!(
            catalog.book.named(name).is_none()
                && targets.insert((name, target.key))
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
    for (algorithm, label, target) in supplemental() {
        if algorithm == name
            && target.sides.contains(&side)
            && *objects.get(target.key)? == format!("tjknobs-knob{}", target.knob)
        {
            result.push((label, target));
        }
    }
    Some(result)
}

fn describe(target: &Binding) -> Value {
    let mut info = json!({"kind":target.kind(),"normalized_endpoints":[0,1],
        "working_write":false,"restore":true});
    match target.kind {
        Kind::HotSwitch => info["hot_switch"] = json!(2),
        Kind::Midi => info["allowed_cc"] = json!(target.editable_cc),
        Kind::Expression => (),
    }
    info
}

impl Editable {
    fn describe(&self) -> Value {
        let mut info = describe(self.target);
        info["current"] = json!(self.old);
        info["replace_only"] = false.into();
        info["remove"] = true.into();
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
            Assignment::Cc { midi_cc, range } => {
                let cc = self
                    .target
                    .editable_cc
                    .iter()
                    .find(|&&cc| cc != midi_cc)
                    .copied()
                    .unwrap_or(midi_cc);
                let next = if range == [0.25, 0.75] {
                    [0.75, 0.25]
                } else {
                    [0.25, 0.75]
                };
                json!({"midi_cc":cc,"range":next})
            }
            _ => unreachable!("the existing record is a decoded controller"),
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
        _ => unreachable!("endpoints follow a validated binding"),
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

/// Move only assignments whose control, mirrors and source are known on
/// both sides. Recompute the side-specific input, keeping order and ranges.
pub(super) fn rebind(name: &str, from: char, to: char, effect: &mut Effect) -> Result<()> {
    let model = BOOK
        .named(name)
        .context("H90 side transfer requires a registered algorithm")?;
    let items = editable(name, from, effect).context("unidentified H90 mapping")?;
    ensure!(
        items.len() == effect.assignments.len(),
        "cannot rebind all H90 controllers"
    );
    for item in items.values() {
        let mapping = item.old.resolve(model, to, item.target.key)?;
        effect.assignments[item.index] = Record::from_mapping(&mapping)?;
    }
    Ok(())
}

/// An opposite-side copy of a registered model must account for every
/// controller and all embedded endpoints using the original side's rules.
pub(super) fn detach_registered(name: &str, side: char, effect: &mut Effect) -> Result<()> {
    let items = editable(name, side, effect).context("unidentified registered H90 mapping")?;
    let positions = items
        .values()
        .map(|item| item.index)
        .collect::<BTreeSet<_>>();
    ensure!(
        positions.len() == effect.assignments.len() && items.len() == positions.len(),
        "unresolved registered H90 controller"
    );
    let raw = effect
        .payload
        .as_mut()
        .context("missing H90 controller fields")?;
    for item in items.values() {
        for (key, _) in endpoints(item.target.key, &item.old) {
            mirror(raw, &key, None)?;
        }
    }
    let fields = Buffer::algorithm(raw)?;
    ensure!(
        native_edit::registered(name, effect, &fields).is_some()
            && !fields
                .keys()
                .any(|key| ["_start_exp", "_end_exp", "_hot_switch"]
                    .iter()
                    .any(|suffix| key.ends_with(suffix))),
        "unresolved registered H90 endpoints"
    );
    effect.assignments.clear();
    Ok(())
}

impl Effect {
    /// The assignment target is the saved object, not a display-name
    /// translation. Keep it private and expose only the checked draft label.
    pub(in crate::h90) fn assignment_drafts(
        &self,
        name: &str,
        side: char,
        profile: &DeviceProfile,
    ) -> Vec<(String, String, Value)> {
        editable(name, side, self)
            .unwrap_or_default()
            .into_iter()
            .map(|(label, item)| {
                (
                    self.assignments[item.index].target.clone(),
                    label.into(),
                    item.describe(),
                )
            })
            .chain(layout::available(self, name, side))
            .chain(layout::named(self, name, side, profile))
            .collect()
    }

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

pub(super) fn available(name: &str, example: &Example, profile: &DeviceProfile) -> Value {
    Value::Object(
        example
            .effect
            .assignment_drafts(name, example.reference.side, profile)
            .into_iter()
            .map(|(_, label, info)| (label, info))
            .collect(),
    )
}

/// No record, saved endpoint, linked key or alternative spelling may
/// occupy a proposed destination. Require the same literal decimal token
/// and verified side, product and layout used for existing assignments.
fn vacant(
    name: &str,
    side: char,
    effect: &Effect,
) -> Option<BTreeMap<&'static str, &'static Binding>> {
    let raw = effect.payload.as_deref()?;
    let fields = Buffer::algorithm(raw).ok()?;
    let raw = std::str::from_utf8(raw).ok()?;
    let targets = candidates(name, side, effect, &fields)?;
    if effect.assignments.len() >= 128 {
        return Some(BTreeMap::new());
    }
    Some(
        targets
            .into_iter()
            .filter(|(_, target)| {
                let key = target.key;
                let object = format!("tjknobs-knob{}", target.knob);
                let prefix = format!("{key}_");
                !effect
                    .assignments
                    .iter()
                    .any(|record| record.target == object)
                    && !fields.contains_key(&object)
                    && fields.get(key).is_some_and(Value::is_f64)
                    && number_token(raw, key).is_ok()
                    && !fields.keys().any(|k| k.starts_with(&prefix))
                    && (target.kind != Kind::Midi || !target.editable_cc.is_empty())
            })
            .collect(),
    )
}

pub(super) fn addable(name: &str, example: &Example) -> Value {
    Value::Object(
        vacant(name, example.reference.side, &example.effect)
            .unwrap_or_default()
            .into_iter()
            .map(|(label, target)| {
                let mut info = describe(target);
                info["add"] = true.into();
                (label.into(), info)
            })
            .chain(layout::addable(
                &example.effect,
                name,
                example.reference.side,
            ))
            .collect(),
    )
}

/// Keep untouched payload bytes, including numeric precision and key
/// order. Reparse the complete flat document after each structural edit.
pub(super) fn mirror(raw: &mut Vec<u8>, key: &str, value: Option<f32>) -> Result<()> {
    let mut expected = Buffer::algorithm(raw)?;
    let text = std::str::from_utf8(raw)?;
    if let Some(value) = value {
        let number = json!(f64::from(value));
        ensure!(
            expected.insert(key.into(), number.clone()).is_none(),
            "existing H90 assignment mirror"
        );
        let end = text
            .trim_end()
            .strip_suffix('}')
            .context("missing H90 payload end")?
            .len();
        let member = format!(",{}:{}", serde_json::to_string(key)?, number);
        raw.splice(end..end, member.bytes());
    } else {
        ensure!(
            expected.remove(key).is_some(),
            "missing H90 assignment mirror"
        );
        let token = number_token(text, key)?;
        let member = text[..token.start]
            .trim_end()
            .strip_suffix(&format!("{}:", serde_json::to_string(key)?))
            .context("ambiguous H90 assignment mirror")?;
        let span = if let Some(prefix) = member.trim_end().strip_suffix(',') {
            prefix.len()..token.end
        } else {
            ensure!(member.trim() == "{", "invalid first H90 assignment mirror");
            let comma = text[token.end..]
                .trim_start()
                .strip_prefix(',')
                .context("missing H90 field after assignment")?;
            member.len()..text.len() - comma.len()
        };
        raw.drain(span);
    }
    ensure!(
        Buffer::algorithm(raw)? == expected,
        "unrelated H90 payload field changed"
    );
    Ok(())
}

pub(super) fn replace(effect: &mut Effect, side: char, bank: &Bank) -> Result<()> {
    let Some(overrides) = &bank.assignments else {
        return Ok(());
    };
    if overrides.values().any(|value| {
        matches!(
            value,
            Assignment::Add { .. } | Assignment::Remove { .. } | Assignment::Restore { .. }
        )
    }) {
        ensure!(
            bank.reference.is_some(),
            "choose an H90 library reference before editing assignments"
        );
    }
    rewrite(effect, side, &bank.algorithm, overrides)
}

// The library path checks its pin above. The independent file path checks
// a complete program and each requested prior record before entering here.
fn rewrite(
    effect: &mut Effect,
    side: char,
    algorithm: &str,
    overrides: &BTreeMap<String, Assignment>,
) -> Result<()> {
    ensure!(
        !overrides.is_empty(),
        "expected at least one native H90 assignment"
    );
    let models =
        editable(algorithm, side, effect).context("no verified assignments on this H90 effect")?;
    let empty =
        vacant(algorithm, side, effect).context("unverified H90 assignment destinations")?;
    let mut revised = effect.clone();
    let raw = revised
        .payload
        .as_mut()
        .context("missing H90 assignment fields")?;
    let mut removed = BTreeSet::new();
    let mut expected = models.keys().copied().collect::<BTreeSet<_>>();
    for (label, value) in overrides {
        let label = label.as_str();
        let slot = models.get(label);
        let vacant = empty.get(label);
        let missing = || {
            format!(
                "no unique matching H90 assignment at {side}.{label}. Check editable_assignments and addable_assignments"
            )
        };
        match value {
            Assignment::Restore { restore: true } => {
                ensure!(slot.is_some() || vacant.is_some(), "{}", missing());
            }
            Assignment::Remove { remove: true } => {
                let slot = slot.with_context(missing)?;
                ensure!(
                    removed.insert(slot.index),
                    "duplicate H90 assignment removal"
                );
                for (key, _) in endpoints(slot.target.key, &slot.old) {
                    mirror(raw, &key, None)?;
                }
                expected.remove(label);
            }
            Assignment::Add { add } => {
                let target = vacant.with_context(missing)?;
                let record = Record::from_mapping(&add.resolve_binding(target, side)?)?;
                for (key, value) in endpoints(target.key, add) {
                    mirror(raw, &key, Some(value))?;
                }
                revised.assignments.push(record);
                expected.insert(label);
            }
            _ => {
                let slot = slot.with_context(missing)?;
                let key = slot.target.key;
                let encoded = Record::from_mapping(&value.resolve_binding(slot.target, side)?)?;
                if encoded == effect.assignments[slot.index] {
                    continue;
                }
                revised.assignments[slot.index] = encoded;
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
        }
    }
    for i in removed.into_iter().rev() {
        revised.assignments.remove(i);
    }
    ensure!(revised.assignments.len() <= 128, "too many H90 assignments");
    let checked =
        editable(algorithm, side, &revised).context("unverified revised H90 assignments")?;
    ensure!(
        checked.keys().copied().eq(expected),
        "H90 assignment readback mismatch"
    );
    *effect = revised;
    Ok(())
}

// Rehearse the exact menu exposed on each pinned example. The same control
// name can have a different controller layout on a second reference.
#[derive(Default, Serialize)]
struct AssignmentChecks {
    targets: usize,
    added: usize,
    removed: usize,
    groups_removed: usize,
    settings_after_removal: usize,
    replaced: usize,
    unchanged_repeats: usize,
    exact_restorations: usize,
}

impl AssignmentChecks {
    fn exercise(
        &mut self,
        lib: &NativeLibrary,
        base: &NativeDraft,
        side: char,
        label: &str,
        operation: Value,
        setting: Option<&Value>,
    ) -> Result<NativeDraft> {
        let i = usize::from(side == 'B');
        let assignment = |value| Adjustment {
            at: format!("{}.assignments", side.to_ascii_lowercase()),
            control: label.into(),
            value,
            scene: None,
        };
        let apply = |draft: &NativeDraft, edits: &[Adjustment]| {
            lib.compile(
                draft.report["yaml"]
                    .as_str()
                    .context("missing H90 draft")?
                    .as_bytes(),
                Some(edits),
            )
        };
        let mut edits = vec![assignment(operation)];
        if let Some(value) = setting {
            edits.push(Adjustment {
                at: side.to_string(),
                control: label.into(),
                value: value.clone(),
                scene: None,
            });
        }
        let changed = apply(base, &edits)?;
        let repeat = apply(&changed, &edits)?;
        let restore = [assignment(json!({"restore":true}))];
        let restored = apply(&repeat, &restore)?;
        let same = apply(&restored, &restore)?;
        ensure!(
            changed.program.effects[1 - i] == base.program.effects[1 - i]
                && changed.program.effects[i].assignments != base.program.effects[i].assignments
                && changed.report["native_changed"] == true
                && repeat.program == changed.program
                && repeat.report["changed"] == false
                && repeat.report["native_changed"] == false
                && restored.program == base.program
                && same.program == base.program
                && same.report["changed"] == false
                && same.report["native_changed"] == false,
            "H90 assignment on {side}.{label} failed to change, repeat or restore"
        );
        self.unchanged_repeats += 1;
        self.exact_restorations += 1;
        Ok(changed)
    }

    fn example(&mut self, lib: &NativeLibrary, name: &str, example: &Example) -> Result<()> {
        let active = available(name, example, &lib.profile);
        let vacant = addable(name, example);
        let active = active
            .as_object()
            .context("missing H90 assignment targets")?;
        let vacant = vacant
            .as_object()
            .context("missing H90 assignment destinations")?;
        if active.is_empty() && vacant.is_empty() {
            return Ok(());
        }
        let side = example.reference.side;
        let base = native_edit::example_draft(lib, name, example)?;
        for (label, info) in active {
            let removal = if info["remove_all"] == true {
                self.groups_removed += 1;
                json!({"remove_all":true})
            } else {
                ensure!(info["remove"] == true, "missing H90 removal type");
                self.removed += 1;
                json!({"remove":true})
            };
            let unbound = self.exercise(lib, &base, side, label, removal.clone(), None)?;
            if let Some(range) = info.get("setting_after_removal") {
                let endpoints = if let Some(points) = range["values"].as_array() {
                    [points.first(), points.last()]
                } else {
                    [range.get("min"), range.get("max")]
                };
                let mut adjusted = false;
                for endpoint in endpoints.into_iter().flatten() {
                    let probe =
                        self.exercise(lib, &base, side, label, removal.clone(), Some(endpoint))?;
                    if probe.program != unbound.program {
                        adjusted = true;
                        break;
                    }
                }
                ensure!(
                    adjusted,
                    "no independent H90 setting after removal at {side}.{label}"
                );
                self.settings_after_removal += 1;
            }
        }
        for (label, info) in vacant {
            let kinds = info["kinds"]
                .as_array()
                .map_or_else(|| std::slice::from_ref(&info["kind"]), Vec::as_slice);
            ensure!(!kinds.is_empty(), "missing H90 assignment kind");
            for kind in kinds {
                let binding = match kind.as_str() {
                    Some("expression") => json!({"expression":[1,0.25]}),
                    Some("hot_switch") => json!({"hot_switch":2,"end":0.25}),
                    Some("midi_cc") => json!({"midi_cc":info["allowed_cc"][0],"range":[0.25,0.75]}),
                    _ => bail!("unexpected H90 assignment kind"),
                };
                self.exercise(lib, &base, side, label, json!({"add":binding}), None)?;
                self.added += 1;
            }
        }
        self.targets += active.len() + vacant.len();
        Ok(())
    }
}

pub(super) fn regression(lib: &NativeLibrary) -> Result<Value> {
    let mut checks = AssignmentChecks::default();
    let mut covered = BTreeSet::new();
    let mut kinds = BTreeSet::new();
    for (name, examples) in &lib.examples {
        for example in examples {
            checks
                .example(lib, name, example)
                .with_context(|| format!("checking {name} controller assignments"))?;
            let side = example.reference.side;
            let i = usize::from(side == 'B');
            let Some(options) = editable(name, side, &example.effect) else {
                continue;
            };
            for (label, item) in options {
                covered.insert((name, side, label));
                let base = native_edit::example_draft(lib, name, example)?;
                let changed = checks.exercise(lib, &base, side, label, item.alternate(), None)?;
                // A replacement must also support the inverse endpoint change
                // without resorting to the explicit reference restore.
                let inverse = [Adjustment {
                    at: format!("{}.assignments", side.to_ascii_lowercase()),
                    control: label.into(),
                    value: serde_json::to_value(item.old)?,
                    scene: None,
                }];
                let yaml = changed.report["yaml"]
                    .as_str()
                    .context("missing H90 draft")?;
                ensure!(
                    changed.report["changed_assignments"][i] == 1
                        && lib.compile(yaml.as_bytes(), Some(&inverse))?.program == base.program,
                    "unexpected native H90 assignment revision"
                );
                checks.replaced += 1;
                kinds.insert(item.target.kind());
            }
        }
    }
    Ok(
        json!({"targets":covered.len(),"kinds":kinds,"unchanged_repeats":covered.len(),
        "exact_reversals":covered.len(),"by_example":checks,"device_writes":0,"hardware_verified":false}),
    )
}
