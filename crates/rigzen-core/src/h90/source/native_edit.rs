//! Offline scalar edits on a pinned native example. A display domain, a
//! matching spelling alone or a directory position cannot authorize a knob.
use super::*;
use crate::h90::{
    Buffer,
    builder::{Assignment as Record, Object},
    edit::{Field, number_token},
    factory::ControlGroup,
};
use display::{DISPLAY, Domain};
use std::sync::LazyLock;

#[path = "native_legacy.rs"]
mod legacy;

#[cfg(test)]
#[path = "native_edit_tests.rs"]
mod tests;

type Keys = BTreeMap<String, String>;

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Profile {
    Objects {
        codes: Vec<u32>,
        objects: Keys,
    },
    Json {
        codes: Vec<u32>,
        product: String,
        version: String,
        fields: Keys,
        #[serde(default)]
        expression: Keys,
        #[serde(default)]
        hot_switch_2: Keys,
        #[serde(default)]
        integer_tokens: BTreeSet<String>,
    },
}

static PROFILES: LazyLock<BTreeMap<String, Profile>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("native_controls.json"))
        .expect("invalid native H90 control profiles")
});

#[derive(Clone, Copy)]
enum Range {
    Registered(&'static Field),
    Display(&'static Domain),
    Menu(&'static str),
}

impl Range {
    fn accepts(self, n: f64) -> bool {
        match self {
            Self::Registered(f) => effects::valid(f, n),
            Self::Menu(labels) => {
                n.fract() == 0. && (0.0..labels.split(',').count() as f64).contains(&n)
            }
            // A choice order is not an ordinal mapping. A dependent number
            // cannot be resolved without also verifying its mode selector.
            Self::Display(d) => {
                matches!(
                    d,
                    Domain::Number { requires: None, .. } | Domain::Values { .. }
                ) && d.accepts_number(n)
            }
        }
    }

    // A decimal endpoint such as 0.01 can be just outside the inclusive
    // range once encoded. Admit only its exact f32 image on readback, never
    // widen the requested domain or substitute the nearest supported value.
    fn accepts_encoded(self, n: f32) -> bool {
        self.accepts(f64::from(n))
            || matches!(self, Self::Display(Domain::Number { requires: None, .. }))
                && self
                    .endpoints()
                    .into_iter()
                    .any(|v| self.accepts(v) && v as f32 == n)
    }

    fn domain(self) -> Value {
        match self {
            Self::Registered(f) => json!({"kind":"number","unit":f.unit,"min":f.min,"max":f.max,
                "integer":f.integer,"choices":f.choices,"labels":f.labels}),
            Self::Display(d) => json!(d),
            Self::Menu(labels) => json!({"kind":"choice","unit":"index","min":0,
                "max":labels.split(',').count()-1,"integer":true,"choices":labels.split(',').collect::<Vec<_>>()}),
        }
    }

    fn endpoints(self) -> [f64; 2] {
        match self {
            Self::Registered(f) => [f.min, f.max],
            Self::Menu(labels) => [0., (labels.split(',').count() - 1) as f64],
            Self::Display(Domain::Number { min, max, .. }) => [*min, *max],
            Self::Display(Domain::Values { values, .. }) => [values[0], values[values.len() - 1]],
            Self::Display(Domain::Choice { .. }) => unreachable!(),
        }
    }
}

struct Control {
    key: &'static str,
    range: Range,
    original: f32,
    encoding: Encoding,
}

#[derive(Clone, Copy)]
enum Encoding {
    Object,
    ObjectInteger,
    Decimal,
    Integer,
}

type Controls = BTreeMap<&'static str, Control>;

impl Control {
    fn describe(&self) -> Value {
        let encoding = match self.encoding {
            Encoding::Object => "object_float32",
            Encoding::ObjectInteger => "object_integer",
            Encoding::Decimal => "json_float",
            Encoding::Integer => "json_integer",
        };
        let mut domain = self.range.domain();
        if matches!(self.encoding, Encoding::Integer) {
            domain["integer"] = true.into();
        }
        json!({"key":self.key,"domain":domain,"encoding":encoding,
               "working_write":false,"tempo_sync":false})
    }

    fn value(&self, value: &ControlValue) -> Result<f32> {
        let n = match (self.range, value) {
            (Range::Registered(f), _) => value.number(f)?,
            (Range::Menu(labels), ControlValue::Label(label)) => labels
                .split(',')
                .position(|option| option == label)
                .context("unknown H90 menu label")?
                as f64,
            (_, ControlValue::Number(n)) => *n,
            _ => bail!("expected a numeric H90 control"),
        };
        let encoded = n as f32;
        ensure!(
            self.range.accepts(n)
                && self.range.accepts_encoded(encoded)
                && (!matches!(self.encoding, Encoding::Integer) || n.fract() == 0.)
                && (n == 0. || encoded != 0.),
            "unsupported native H90 value"
        );
        Ok(encoded)
    }

    fn apply(&self, effect: &mut Effect, next: f32) -> Result<()> {
        if self.original == next {
            return Ok(());
        }
        match self.encoding {
            Encoding::Object | Encoding::ObjectInteger => {
                let object = effect
                    .objects
                    .iter_mut()
                    .find(|o| o.name == self.key)
                    .context("missing H90 control object")?;
                let value = object
                    .properties
                    .iter_mut()
                    .find(|(id, _, _)| *id == 0)
                    .context("missing H90 control property")?;
                value.2 = match (self.encoding, value.1) {
                    (Encoding::Object, 1) => next.to_bits(),
                    (Encoding::ObjectInteger, 3) => next as u32,
                    _ => bail!("H90 control property type changed"),
                };
            }
            Encoding::Decimal | Encoding::Integer => {
                let raw = effect
                    .payload
                    .as_mut()
                    .context("missing H90 JSON payload")?;
                let value = match self.encoding {
                    Encoding::Integer => json!(next as i32),
                    _ => json!(f64::from(next)),
                };
                replace_number(raw, self.key, value)?;
            }
        }
        Ok(())
    }
}

pub(super) fn replace_number(raw: &mut Vec<u8>, key: &str, value: Value) -> Result<()> {
    let mut expected = Buffer::algorithm(raw)?;
    let span = number_token(std::str::from_utf8(raw)?, key)?;
    raw.splice(span, serde_json::to_vec(&value)?);
    expected.insert(key.into(), value);
    ensure!(
        Buffer::algorithm(raw)? == expected,
        "unexpected H90 payload changes"
    );
    Ok(())
}

/// The object name must occur in the captured directory and saved example. Its
/// independent value property has no linked position or active subdivision.
/// Never update a mapped target or silently infer a missing property.
fn object_value(object: &Object) -> Option<f32> {
    let mut result = None;
    for &(id, kind, bits) in &object.properties {
        match (id, kind, bits) {
            (0, 1, _) if result.is_none() => result = Some(f32::from_bits(bits)),
            (2, 3, 0) => (),
            _ => return None,
        }
    }
    result
}

fn objects(name: &str, effect: &Effect, groups: &[ControlGroup], keys: &'static Keys) -> Controls {
    let Some(model) = DISPLAY.get(name) else {
        return Controls::new();
    };
    let directory = groups
        .iter()
        .flat_map(|g| g.objects.iter().map(String::as_str))
        .collect::<BTreeSet<_>>();
    if effect.assignments.iter().any(|m| {
        !directory.contains(m.target.as_str())
            && !matches!(
                m.target.as_str(),
                "alg-in-gain-obj" | "alg-out-gain-obj" | "alg-hotknob-obj"
            )
    }) {
        return Controls::new();
    }
    let numbers = keys.iter().filter_map(|(label, key)| {
        Some((
            label.as_str(),
            key.as_str(),
            Range::Display(model.controls.get(label)?),
        ))
    });
    let choices = crate::h90::comparison::object_menus(name, effect.code)
        .map(|(label, key, menu)| (label, key, Range::Menu(menu)));
    numbers
        .chain(choices)
        .filter_map(|(control, key, range)| {
            if !directory.contains(key) || effect.assignments.iter().any(|m| m.target == key) {
                return None;
            }
            let mut rows = effect.objects.iter().filter(|o| o.name == key);
            let object = rows.next()?;
            let (original, encoding) = match range {
                Range::Menu(_) => {
                    let &[(0, 3, index)] = object.properties.as_slice() else {
                        return None;
                    };
                    (index as f32, Encoding::ObjectInteger)
                }
                _ => (object_value(object)?, Encoding::Object),
            };
            (rows.next().is_none() && range.accepts_encoded(original)).then_some((
                control,
                Control {
                    key,
                    range,
                    original,
                    encoding,
                },
            ))
        })
        .collect()
}

type Payload = serde_json::Map<String, Value>;

/// An unregistered legacy knob is accepted only when each controller is
/// independently accounted for by a known mapping on another control.
fn expression_target<'a>(
    record: &Record,
    side: char,
    expression: &'a Keys,
    fields: &Payload,
) -> Option<&'a str> {
    let knob = record.target.strip_prefix("tjknobs-knob")?;
    let key = expression.get(knob)?;
    let endpoint = |suffix| {
        fields
            .get(&format!("{key}_{suffix}_exp"))?
            .as_f64()
            .map(Scalar::Float)
    };
    let mapping = Mapping {
        knob: knob.parse().ok()?,
        control: key.clone(),
        kind: "expression".into(),
        source_code: Some(u8::from(side == 'B')),
        cc: None,
        hot_switch: None,
        start: endpoint("start")?,
        end: endpoint("end")?,
    };
    (Record::from_mapping(&mapping).ok()? == *record).then_some(key)
}

fn switch_target<'a>(record: &Record, keys: &'a Keys, fields: &Payload) -> Option<&'a str> {
    let knob = record.target.strip_prefix("tjknobs-knob")?;
    let key = keys.get(knob)?;
    let mapping = Mapping {
        knob: knob.parse().ok()?,
        control: key.clone(),
        kind: "hot_switch".into(),
        source_code: None,
        cc: None,
        hot_switch: Some(2),
        start: Scalar::Float(0.),
        end: Scalar::Float(fields.get(&format!("{key}_hot_switch"))?.as_f64()?),
    };
    (Record::from_mapping(&mapping).ok()? == *record).then_some(key)
}

pub(super) fn registered(name: &str, effect: &Effect, fields: &Payload) -> Option<&'static Model> {
    let model = BOOK.named(name)?;
    (effect.code == model.code
        && effect.properties.get(&4)?.scalar == PropertyValue::Integer(0)
        && fields
            .get("tsyn")
            .is_none_or(|v| v.as_bool() == Some(false))
        && fields.get("algorithm_name")?.as_str()? == name
        && fields.get("product_id")?.as_str()? == model.product
        && fields.get("version")?.as_str()? == model.version
        && fields.values().all(|v| !v.is_array() && !v.is_object())
        && model.controls.iter().all(|f| {
            fields
                .get(f.key)
                .and_then(Value::as_f64)
                .is_some_and(|n| effects::valid(f, n))
        }))
    .then_some(model)
}

/// When an assignment has an unknown knob number it may target any
/// unlocated control. Only expose explicitly distinct known knobs then.
pub(super) fn registered_targets(
    model: &'static Model,
    side: char,
    effect: &Effect,
) -> Option<BTreeSet<&'static str>> {
    let mut known = BTreeMap::new();
    for target in model.mappings.iter().filter(|t| t.sides.contains(&side)) {
        known.insert(target.knob, target.key);
    }
    for (i, field) in model.controls.iter().enumerate() {
        if let Some(input) = model.working_input(side, i) {
            known.insert(input.knob(), field.key);
        }
    }
    let mut blocked = BTreeSet::new();
    let mut unknown = false;
    for row in &effect.assignments {
        if let Some(token) = row.target.strip_prefix("tjknobs-knob") {
            let knob = token.parse::<u8>().ok()?;
            if row.kind != 1 || !(1..=10).contains(&knob) || token != knob.to_string() {
                return None;
            }
            if let Some(&key) = known.get(&knob) {
                blocked.insert(key);
            } else {
                unknown = true;
            }
        } else {
            let key = row.target.strip_suffix("-obj")?;
            let switch = model
                .controls
                .iter()
                .find(|f| f.key == key && f.working_switch.is_some())?;
            blocked.insert(switch.key);
        }
    }
    if unknown {
        blocked.extend(
            model
                .controls
                .iter()
                .map(|f| f.key)
                .filter(|k| !known.values().any(|v| v == k)),
        );
    }
    Some(blocked)
}

fn payload_controls(name: &str, side: char, effect: &Effect, raw: &[u8]) -> Option<Controls> {
    let fields = Buffer::algorithm(raw).ok()?;
    let raw = std::str::from_utf8(raw).ok()?;
    if fields.get("algorithm_name")?.as_str()? != name
        || fields
            .get("tsyn")
            .is_some_and(|v| v.as_bool() != Some(false))
        || fields
            .values()
            .any(|entry| entry.is_object() || entry.is_array())
    {
        return None;
    }
    let product = fields.get("product_id")?.as_str()?;
    let version = fields.get("version")?.as_str()?;
    let mut blocked = BTreeSet::new();
    let mut candidates = Vec::new();
    if let Some(model) = registered(name, effect, &fields) {
        blocked = registered_targets(model, side, effect)?;
        for f in &model.controls {
            candidates.push((f.name, f.key, Range::Registered(f), f.integer));
        }
    } else if let Some(keys) = legacy::keys(name, side, effect, &fields) {
        for (label, key) in keys {
            let range = legacy::range(name, label, key)?;
            candidates.push((label.as_str(), key.as_str(), range, false));
        }
    } else {
        let Profile::Json {
            codes,
            product: id,
            version: rev,
            fields: keys,
            expression,
            hot_switch_2,
            integer_tokens,
        } = PROFILES.get(name)?
        else {
            return None;
        };
        if !codes.contains(&effect.code) || product != id || version != rev {
            return None;
        }
        for row in &effect.assignments {
            let target = expression_target(row, side, expression, &fields)
                .or_else(|| switch_target(row, hot_switch_2, &fields))?;
            if !blocked.insert(target) {
                return None;
            }
        }
        let model = DISPLAY.get(name)?;
        for (label, key) in keys {
            let range = Range::Display(model.controls.get(label)?);
            candidates.push((
                label.as_str(),
                key.as_str(),
                range,
                integer_tokens.contains(key),
            ));
        }
    }
    Some(
        candidates
            .into_iter()
            .filter_map(|(label, key, range, integer)| {
                // Protect associated expression, HotSwitch and pre-taper fields,
                // including unknown companions with the same key prefix.
                let prefix = format!("{key}_");
                if blocked.contains(key)
                    || fields.keys().any(|k| k.starts_with(&prefix))
                    || number_token(raw, key).is_err()
                {
                    return None;
                }
                let v = fields.get(key)?;
                let encoding = if v.is_f64() {
                    Encoding::Decimal
                } else if v.is_i64() && integer {
                    Encoding::Integer
                } else {
                    return None;
                };
                let n = v.as_f64()?;
                let original = n as f32;
                ((n == 0. || original != 0.)
                    && (range.accepts(n) || n == f64::from(original))
                    && range.accepts_encoded(original))
                .then_some((
                    label,
                    Control {
                        key,
                        range,
                        original,
                        encoding,
                    },
                ))
            })
            .collect(),
    )
}

fn inspect(name: &str, side: char, effect: &Effect, profile: &DeviceProfile) -> Controls {
    if effect
        .properties
        .get(&4)
        .is_none_or(|p| p.scalar != PropertyValue::Integer(0))
    {
        return Controls::new();
    }
    if let Some(raw) = &effect.payload {
        return payload_controls(name, side, effect, raw).unwrap_or_default();
    }
    if let Some(Profile::Objects {
        codes,
        objects: keys,
    }) = PROFILES.get(name)
        && codes.contains(&effect.code)
        && let Some(groups) = profile.control_groups(name)
    {
        return objects(name, effect, groups, keys);
    }
    Controls::new()
}

impl Effect {
    /// Resolve a working label only through the unique, independently
    /// editable field on this exact effect. Display names can be abbreviated.
    pub(in crate::h90) fn draft_control_for(
        &self,
        name: &str,
        side: char,
        key: &str,
        profile: &DeviceProfile,
    ) -> Option<&'static str> {
        let mut aliases = inspect(name, side, self, profile)
            .into_iter()
            .filter_map(|(label, control)| (control.key == key).then_some(label));
        let label = aliases.next()?;
        aliases.next().is_none().then_some(label)
    }
}

pub(super) fn available(name: &str, example: &Example, profile: &DeviceProfile) -> Value {
    let matches = inspect(name, example.reference.side, &example.effect, profile);
    Value::Object(
        matches
            .iter()
            .map(|(&label, c)| (label.into(), c.describe()))
            .collect(),
    )
}

pub(super) fn controls(
    effect: &mut Effect,
    side: char,
    bank: &Bank,
    profile: &DeviceProfile,
) -> Result<()> {
    let matches = inspect(&bank.algorithm, side, effect, profile);
    let edits = bank.controls.iter().map(|(label, value)| {
        let control = matches.get(label.as_str()).with_context(||
            format!("no editable native H90 control {side}.{label} on this reference. Check editable_controls"))?;
        Ok((control, control.value(value)?))
    }).collect::<Result<Vec<_>>>()?;
    for (control, next) in edits {
        control.apply(effect, next)?;
    }
    Ok(())
}

pub(super) fn example_draft(
    lib: &NativeLibrary,
    name: &str,
    example: &Example,
) -> Result<NativeDraft> {
    let mut doc = json!({"format":draft::FORMAT,"version":1,"name":"Knob check"});
    let index = usize::from(example.reference.side == 'B');
    if index == 1 {
        let left = lib
            .examples
            .iter()
            .find(|(_, options)| options.iter().any(|e| e.usable('A')))
            .context("missing H90 side A")?
            .0;
        doc["a"] = json!({"algorithm":left});
    }
    doc[["a", "b"][index]] = json!({"algorithm":name,"reference":example.reference});
    let base = lib.compile(&serde_json::to_vec(&doc)?, None)?;
    ensure!(
        base.program.effects[index] == example.effect,
        "H90 reference changed"
    );
    Ok(base)
}

/// Exercise each eligible control once, starting at a real, checked
/// reference and retaining all of its other settings and assignments.
pub(super) fn regression(lib: &NativeLibrary) -> Result<Value> {
    let mut covered = BTreeSet::new();
    let mut algorithms = BTreeSet::new();
    let mut by_object = 0;
    for (name, examples) in &lib.examples {
        for example in examples {
            let side = example.reference.side;
            let mut controls = inspect(name, side, &example.effect, &lib.profile);
            controls.retain(|&label, _| covered.insert((name, label)));
            if controls.is_empty() {
                continue;
            }
            let index = usize::from(side == 'B');
            let base = example_draft(lib, name, example)?;
            for (label, control) in controls {
                let value = control
                    .range
                    .endpoints()
                    .into_iter()
                    .find(|v| *v as f32 != control.original)
                    .context("missing reversible H90 control")?;
                let edits = [Adjustment {
                    at: side.to_string(),
                    control: label.into(),
                    value: json!(value),
                    scene: None,
                }];
                let apply = |draft: &NativeDraft| {
                    lib.compile(
                        draft.report["yaml"]
                            .as_str()
                            .context("missing H90 draft")?
                            .as_bytes(),
                        Some(&edits),
                    )
                };
                let revised = apply(&base)?;
                let repeat = apply(&revised)?;
                let actual = &revised.program.effects[index];
                let mut expected = base.program.clone();
                let observed = inspect(name, side, actual, &lib.profile);
                ensure!(
                    observed
                        .get(label)
                        .is_some_and(|c| c.key == control.key && c.original == value as f32),
                    "H90 native control did not survive readback: {name}.{label}"
                );
                // Independently mask the one changed scalar and compare
                // every remaining field including the other side.
                match control.encoding {
                    Encoding::Object | Encoding::ObjectInteger => {
                        by_object += 1;
                        let row = expected.effects[index]
                            .objects
                            .iter_mut()
                            .find(|o| o.name == control.key)
                            .context("missing H90 object")?;
                        let v = row
                            .properties
                            .iter_mut()
                            .find(|p| p.0 == 0)
                            .context("missing H90 value")?;
                        v.2 = if matches!(control.encoding, Encoding::ObjectInteger) {
                            value as u32
                        } else {
                            (value as f32).to_bits()
                        };
                    }
                    _ => {
                        let before = example
                            .effect
                            .payload
                            .as_deref()
                            .context("missing H90 payload")?;
                        let after = actual.payload.as_deref().context("missing H90 payload")?;
                        let a = number_token(std::str::from_utf8(before)?, control.key)?;
                        let b = number_token(std::str::from_utf8(after)?, control.key)?;
                        ensure!(
                            before[..a.start] == after[..b.start]
                                && before[a.end..] == after[b.end..],
                            "H90 native control changed unrelated JSON"
                        );
                        expected.effects[index].payload.clone_from(&actual.payload);
                    }
                }
                ensure!(
                    expected == revised.program
                        && revised.program == repeat.program
                        && revised.report["native_changed"] == true
                        && repeat.report["native_changed"] == false,
                    "H90 control revision or repeat changed unrelated data"
                );
                algorithms.insert(name);
            }
        }
    }
    Ok(
        json!({"algorithms":algorithms.len(),"controls":covered.len(),"object_controls":by_object,
            "json_controls":covered.len()-by_object,"unchanged_repeats":covered.len(),
            "device_writes":0,"hardware_verified":false}),
    )
}
