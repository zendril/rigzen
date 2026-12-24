//! Offline scalar edits on a pinned native example. A display domain, a
//! matching spelling alone or a directory position cannot authorize a knob.
use super::*;
use crate::h90::comparison::native_controls::Kind as NativeKind;
use crate::h90::{
    Buffer,
    builder::{Assignment as Record, Object},
    edit::{Field, number_token},
    factory::ControlGroup,
};
use display::{DISPLAY, Domain};
use std::sync::LazyLock;

#[path = "native_guarded.rs"]
pub(super) mod guarded;
#[path = "native_legacy.rs"]
mod legacy;
pub(super) use legacy::SWITCH_KEYS;

pub(super) fn known_controller(record: &Record) -> bool {
    legacy::source(record).is_some()
}

pub(super) fn local_controller(record: &Record) -> Option<u8> {
    legacy::controller_header(record)
}

pub(super) fn portable_layout(name: &str, side: char, effect: &Effect, fields: &Payload) -> bool {
    (legacy::complete(name, side, effect, fields) && verified_layout(name, side, effect, fields))
        || complete_json::matches(name, side, effect, fields)
        || complete_json::preserved(name, side, effect, fields)
}

pub(super) fn preserved_assignments(name: &str, side: char, effect: &Effect) -> bool {
    effect
        .payload
        .as_deref()
        .and_then(|raw| Buffer::algorithm(raw).ok())
        .is_some_and(|fields| complete_json::preserved(name, side, effect, &fields))
}
#[path = "native_measured.rs"]
mod measured;
#[path = "native_reviewed.rs"]
mod reviewed;
use reviewed::{point, reviewed_object, trigger_mode};

pub(super) fn verified_layout(
    name: &str,
    side: char,
    effect: &Effect,
    fields: &serde_json::Map<String, Value>,
) -> bool {
    legacy::keys(name, side, effect, fields).is_some()
}

#[cfg(test)]
#[path = "native_edit_tests.rs"]
mod tests;

type Keys = BTreeMap<String, String>;

#[path = "native_json.rs"]
mod complete_json;

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Profile {
    Preserved {
        preserved: complete_json::Preserved,
    },
    Objects {
        codes: Vec<u32>,
        objects: Keys,
        /// Exact native object + working index, for raw domains that
        /// differ from the abstract display documentation.
        #[serde(default)]
        independent: BTreeMap<String, u32>,
        #[serde(default)]
        position_pairs: BTreeMap<String, [(f32, f32); 2]>,
        #[serde(default)]
        tempo_independent: BTreeSet<String>,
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
        portable: Option<complete_json::Fields>,
    },
}

static PROFILES: LazyLock<BTreeMap<String, Profile>> =
    LazyLock::new(|| crate::h90::profile::active("native_controls"));

pub(super) fn validate_profile(
    input: Sections<'_>,
    catalog: &Catalog,
    displays: &BTreeMap<String, display::Display>,
) -> Result<()> {
    let profiles = input.read::<BTreeMap<String, Profile>>("native_controls")?;
    ensure!(!profiles.is_empty(), "empty H90 native controls");
    for (name, profile) in &profiles {
        if let Profile::Preserved { preserved } = profile {
            preserved.validate(name, catalog)?;
            continue;
        }
        let layout = catalog
            .native
            .effects
            .get(name)
            .context("missing H90 native layout")?;
        let display = displays.get(name).context("missing H90 display layout")?;
        let (codes, keys) =
            match profile {
                Profile::Preserved { .. } => unreachable!(),
                Profile::Objects {
                    codes,
                    objects,
                    independent,
                    position_pairs,
                    tempo_independent,
                } => {
                    let menus = catalog
                        .live
                        .menus
                        .iter()
                        .filter(|m| m.algorithm == name)
                        .map(|m| m.label)
                        .collect::<BTreeSet<_>>();
                    ensure!(
                        layout.product.is_none()
                            && codes.contains(&layout.code)
                            && objects.iter().all(|(label, key)| key.ends_with("-obj")
                                && !menus.contains(label.as_str()))
                            && tempo_independent
                                .iter()
                                .all(|k| objects.contains_key(k) || menus.contains(k.as_str())),
                        "invalid H90 object controls for {name}"
                    );
                    let mut labels = BTreeSet::new();
                    ensure!(
                        position_pairs.keys().all(|k| independent.contains_key(k)),
                        "orphaned H90 position pair"
                    );
                    for (key, &index) in independent {
                        let domain = catalog
                            .live
                            .numeric(name, index)
                            .context("missing H90 working domain")?;
                        ensure!(
                            match (domain.widget, position_pairs.get(key)) {
                                (31, Some([a, b])) =>
                                    a.0 < b.0
                                        && a.1 < b.1
                                        && [a, b].into_iter().all(|&(value, position)| {
                                            (domain.min..=domain.max).contains(&value)
                                                && (0.0..=1.0).contains(&position)
                                        }),
                                (1, None) => domain.step.is_none(),
                                _ => false,
                            } && labels.insert(domain.label)
                                && !objects.contains_key(domain.label)
                                && !objects.values().any(|s| s == key)
                                && !menus.contains(domain.label)
                                && layout.controls.get(index as usize).is_some_and(|k| k
                                    .saved
                                    .as_ref()
                                    == Some(key)
                                    && k.object == *key
                                    && k.kind == NativeKind::Float),
                            "invalid H90 object field {name}.{key}"
                        );
                    }
                    (codes, objects)
                }
                Profile::Json {
                    codes,
                    product,
                    version,
                    fields,
                    expression,
                    hot_switch_2,
                    integer_tokens,
                    portable,
                } => {
                    if let Some(schema) = portable {
                        schema.validate(
                            name,
                            layout.controls.iter().filter_map(|k| k.saved.as_deref()),
                            fields,
                            integer_tokens,
                            expression,
                            hot_switch_2,
                        )?;
                    }
                    // Different saved revisions can share the same product and fields
                    // without having the working comparison's exact algorithm code.
                    ensure!(
                        layout.product.as_ref() == Some(product)
                            && layout.version.as_ref() == Some(version)
                            && codes
                                .iter()
                                .all(|&c| c != 0 && catalog.book.code(c).is_none())
                            && integer_tokens
                                .iter()
                                .all(|key| fields.values().any(|v| v == key))
                            && expression.iter().chain(hot_switch_2).all(|(number, key)| {
                                number
                                    .parse::<u8>()
                                    .is_ok_and(|i| i.to_string() == *number && layout.knob(i, key))
                            }),
                        "invalid H90 saved control identities for {name}"
                    );
                    (codes, fields)
                }
            };
        let mut saved = BTreeSet::new();
        ensure!(
            !codes.is_empty()
                && codes.iter().collect::<BTreeSet<_>>().len() == codes.len()
                && (!keys.is_empty()
                    || matches!(profile,Profile::Objects{independent,..} if !independent.is_empty())),
            "invalid H90 native effect codes or controls for {name}"
        );
        for (label, key) in keys {
            ensure!(
                saved.insert(key)
                    && layout
                        .controls
                        .iter()
                        .any(|r| r.kind == NativeKind::Float && r.saved.as_ref() == Some(key))
                    && unconditional(display, label),
                "invalid H90 native numeric binding {name}.{label}"
            );
        }
    }
    for (name, extra) in input.read::<BTreeMap<String, display::Display>>("display_objects")? {
        ensure!(
            matches!(profiles.get(&name),Some(Profile::Objects{objects,..})
            if extra.controls.keys().all(|label|objects.contains_key(label))),
            "missing H90 object bindings in {name}"
        );
    }
    legacy::validate_profile(input, catalog, displays, &profiles)
}

fn unconditional(display: &display::Display, label: &str) -> bool {
    matches!(
        display.controls.get(label),
        Some(Domain::Number { requires: None, .. } | Domain::Values { .. })
    )
}

#[derive(Clone, Copy)]
enum Range {
    Registered(&'static Field),
    Display(&'static Domain),
    Menu(&'static str),
    /// Exactly two direct scalars, never a range or a taper.
    Points([f32; 2], &'static str),
    /// Preserve an existing in-bounds raw scalar. The only other
    /// supported scalar is a separately measured working value.
    Measured {
        min: f32,
        max: f32,
        tested: f32,
    },
    Observed {
        min: f64,
        max: f64,
        unit: &'static str,
        whole: bool,
    },
}

impl Range {
    fn accepts(self, n: f64) -> bool {
        match self {
            Self::Registered(f) => effects::valid(f, n),
            Self::Points(points, _) => points.iter().any(|&v| f64::from(v) == n),
            Self::Measured { tested, .. } => f64::from(tested) == n,
            Self::Observed { min, max, .. } => (min..=max).contains(&n),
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
        matches!(self, Self::Measured {min,max,..} if (min..=max).contains(&n))
            || self.accepts(f64::from(n))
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
            Self::Points(values, unit) => json!({"kind":"values","values":values,"unit":unit}),
            Self::Measured { tested, .. } => {
                json!({"kind":"values","values":[tested],"unit":"raw"})
            }
            Self::Observed {
                min,
                max,
                unit,
                whole,
            } => json!({
                "kind":"number","min":min,"max":max,"unit":unit,"integer":whole
            }),
            Self::Menu(labels) => json!({"kind":"choice","unit":"index","min":0,
                "max":labels.split(',').count()-1,"integer":true,"choices":labels.split(',').collect::<Vec<_>>()}),
        }
    }

    fn endpoints(self) -> [f64; 2] {
        match self {
            Self::Registered(f) => [f.min, f.max],
            Self::Points(points, _) => points.map(f64::from),
            Self::Measured { min, tested, .. } => [min.into(), tested.into()],
            Self::Observed { min, max, .. } => [min, max],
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
    tempo_sync: bool,
    requires: Option<(&'static str, &'static str)>,
}

#[derive(Clone, Copy)]
enum Encoding {
    Object,
    Positioned([(f32, f32); 2]),
    ObjectInteger,
    Decimal,
    Integer,
}

type Controls = BTreeMap<&'static str, Control>;

impl Control {
    fn describe(&self) -> Value {
        let encoding = match self.encoding {
            Encoding::Object => "object_float32",
            Encoding::Positioned(_) => "object_value_position",
            Encoding::ObjectInteger => "object_integer",
            Encoding::Decimal => "json_float",
            Encoding::Integer => "json_integer",
        };
        let mut domain = self.range.domain();
        if matches!(self.encoding, Encoding::Integer) {
            domain["integer"] = true.into();
        }
        if let Some((selector, label)) = self.requires {
            domain["requires"] = json!({"control":selector,"any_of":[label]});
        }
        json!({"key":self.key,"domain":domain,"encoding":encoding,
               "working_write":false,"tempo_sync":self.tempo_sync})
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
        // A display entry can require a whole number even when the
        // untouched stored scalar has a fractional part.
        let whole = matches!(self.encoding, Encoding::Integer)
            || matches!(self.range, Range::Observed { whole: true, .. });
        ensure!(
            self.range.accepts(n)
                && self.range.accepts_encoded(encoded)
                && (!whole || n.fract() == 0.)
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
            Encoding::Object | Encoding::Positioned(_) | Encoding::ObjectInteger => {
                let object = effect
                    .objects
                    .iter_mut()
                    .find(|o| o.name == self.key)
                    .context("missing H90 control object")?;
                if let Encoding::Positioned(points) = self.encoding {
                    let position = object
                        .properties
                        .iter_mut()
                        .find(|(i, k, _)| (*i, *k) == (1, 1))
                        .context("missing saved H90 position")?;
                    position.2 = point(&points, next)
                        .context("unknown H90 scalar and position")?
                        .to_bits();
                }
                let value = object
                    .properties
                    .iter_mut()
                    .find(|(id, _, _)| *id == 0)
                    .context("missing H90 control property")?;
                value.2 = match (self.encoding, value.1) {
                    (Encoding::Object | Encoding::Positioned(_), 1) => next.to_bits(),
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

fn objects(name: &str, effect: &Effect, groups: &[ControlGroup]) -> Controls {
    let directory = groups
        .iter()
        .flat_map(|g| g.objects.iter().map(String::as_str))
        .collect::<BTreeSet<_>>();
    object_controls(name, effect, &directory)
}

fn object_controls(name: &str, effect: &Effect, directory: &BTreeSet<&str>) -> Controls {
    let Some(Profile::Objects {
        codes,
        objects: keys,
        independent,
        tempo_independent,
        ..
    }) = PROFILES.get(name)
    else {
        return Controls::new();
    };
    let Some(tempo_sync) = tempo_mode(effect).filter(|_| codes.contains(&effect.code)) else {
        return Controls::new();
    };
    let Some(model) = DISPLAY.get(name) else {
        return Controls::new();
    };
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
    let mut controls: Controls = numbers
        .chain(choices)
        .filter_map(|(control, key, range)| {
            if !directory.contains(key) || effect.assignments.iter().any(|m| m.target == key) {
                return None;
            }
            let mut rows = effect.objects.iter().filter(|o| o.name == key);
            let object = rows.next()?;
            // In tempo mode only reviewed independent scalars are editable.
            // Even a dormant subdivision or an extra position disqualifies one.
            if tempo_sync && (!tempo_independent.contains(control) || object.properties.len() != 1)
            {
                return None;
            }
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
                    tempo_sync,
                    requires: None,
                },
            ))
        })
        .collect();
    if !tempo_sync {
        for (key, &index) in independent {
            if let Some((label, control)) = reviewed_object(name, index, key, effect, directory) {
                controls.insert(label, control);
            }
        }
        if name == "Stutter"
            && effect.code == 0
            && controls.contains_key("Chance")
            && controls.contains_key("Env Sens")
            && let Some(c) = trigger_mode(effect, directory)
        {
            controls.insert("Trigger Mode", c);
        }
    }
    // Quant Error is conditional on a separate, exact menu value. Both
    // objects must be present, independent and unassigned on this side.
    if name == "VocalShift"
        && !tempo_sync
        && let Some(Control {
            range: Range::Menu("off,on"),
            key: "Quant-obj",
            original: 1.,
            ..
        }) = controls.get("Quant")
        && let Some(control) = quant_error(effect, directory)
    {
        controls.insert("Quant Error", control);
    }
    controls
}

fn quant_error(effect: &Effect, directory: &BTreeSet<&str>) -> Option<Control> {
    const KEY: &str = "quant_thresh-obj";
    let (_, _, "Quant Error", 1, min, max, "cents") =
        crate::h90::install::numeric_domain("VocalShift", 29)?
    else {
        return None;
    };
    let mut rows = effect.objects.iter().filter(|o| o.name == KEY);
    let &[(0, 1, bits)] = rows.next()?.properties.as_slice() else {
        return None;
    };
    let original = f32::from_bits(bits);
    if rows.next().is_some()
        || !directory.contains(KEY)
        || effect.assignments.iter().any(|r| r.target == KEY)
        || !(min..=max).contains(&original)
        || original.fract() != 0.
    {
        return None;
    }
    Some(Control {
        key: KEY,
        range: Range::Observed {
            min: min.into(),
            max: max.into(),
            unit: "cents",
            whole: true,
        },
        original,
        encoding: Encoding::Object,
        tempo_sync: false,
        requires: Some(("Quant", "on")),
    })
}

fn tempo_mode(effect: &Effect) -> Option<bool> {
    match effect.properties.get(&4)?.scalar {
        PropertyValue::Integer(0) => Some(false),
        PropertyValue::Integer(1) => Some(true),
        _ => None,
    }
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

fn registered_knobs(model: &'static Model, side: char) -> BTreeMap<u8, &'static str> {
    let mut known = BTreeMap::new();
    for target in model.mappings.iter().filter(|t| t.sides.contains(&side)) {
        known.insert(target.knob, target.key);
    }
    for (i, field) in model.controls.iter().enumerate() {
        if let Some(input) = model.working_input(side, i) {
            known.insert(input.knob(), field.key);
        }
    }
    // The recalled Spring B layout also identifies these two numbered
    // knobs. Neither is a registered working-input operation. In particular,
    // an assignment on Decay is distinct from the named switch objects.
    if model.name == "Spring" && side == 'B' {
        known.extend([(9, "dcay"), (7, "nspr")]);
    }
    known
}

/// When an assignment has an unknown knob number it may target any
/// unlocated control. Only expose explicitly distinct known knobs then.
pub(super) fn registered_targets(
    model: &'static Model,
    side: char,
    effect: &Effect,
) -> Option<BTreeSet<&'static str>> {
    let known = registered_knobs(model, side);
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
    let tempo_sync = tempo_mode(effect)?;
    if fields.get("algorithm_name")?.as_str()? != name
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
    let mut checked_layout = false;
    if let Some(model) = registered(name, effect, &fields) {
        blocked = registered_targets(model, side, effect)?;
        for f in &model.controls {
            candidates.push((f.name, f.key, Range::Registered(f), f.integer));
        }
    } else if let Some(keys) = legacy::keys(name, side, effect, &fields) {
        checked_layout = true;
        for (label, key, range) in keys {
            candidates.push((label, key, range, false));
        }
    } else {
        if tempo_sync
            || fields
                .get("tsyn")
                .is_some_and(|v| v.as_bool() != Some(false))
        {
            return None;
        }
        let Profile::Json {
            codes,
            product: id,
            version: rev,
            fields: keys,
            expression,
            hot_switch_2,
            integer_tokens,
            ..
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
                    || fields.keys().any(|k| {
                        k.starts_with(&prefix)
                            && !(checked_layout && legacy::preserved(name, key, k))
                    })
                    || number_token(raw, key).is_err()
                {
                    return None;
                }
                let requires = if name == "MicroPitch" && key == "mrat" {
                    if !fields.get("shape")?.is_f64()
                        || fields["shape"].as_f64() != Some(1.0)
                        || fields.keys().any(|k| k.starts_with("shape_"))
                    {
                        return None;
                    }
                    Some(("Shape", "LFO"))
                } else {
                    None
                };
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
                        tempo_sync,
                        requires,
                    },
                ))
            })
            .collect(),
    )
}

/// Bind named controllers through the captured directory and the same
/// domain check used after a removal. This cannot synthesize a source.
pub(super) fn mapped_objects(
    name: &str,
    effect: &Effect,
    profile: &DeviceProfile,
) -> BTreeMap<&'static str, (&'static str, Value)> {
    let mut matched = BTreeMap::new();
    let Some(groups) = profile.control_groups(name) else {
        return matched;
    };
    if effect.payload.is_some() || effect.assignments.is_empty() {
        return matched;
    }
    let mut unbound = effect.clone();
    unbound.assignments.clear();
    for (label, control) in objects(name, &unbound, groups) {
        let key = control.key;
        let records = effect
            .assignments
            .iter()
            .filter(|r| r.target == key)
            .collect::<Vec<_>>();
        if records.is_empty()
            || records
                .iter()
                .any(|r| legacy::controller_header(r).is_none())
            || !effect
                .objects
                .iter()
                .any(|o| o.name == key && o.properties.len() == 1)
            || control.requires.is_some()
        {
            continue;
        }
        let mut removed = effect.clone();
        removed.assignments.retain(|r| r.target != key);
        if objects(name, &removed, groups)
            .get(label)
            .is_some_and(|c| c.key == key)
        {
            matched.insert(label, (key, control.describe()["domain"].clone()));
        }
    }
    matched
}

pub(super) fn independent_decimals(
    name: &str,
    side: char,
    effect: &Effect,
) -> Option<Vec<(&'static str, &'static str)>> {
    let fields = payload_controls(name, side, effect, effect.payload.as_deref()?)?;
    Some(
        fields
            .into_iter()
            .filter_map(|(label, c)| {
                (matches!(c.encoding, Encoding::Decimal) && !c.tempo_sync && c.requires.is_none())
                    .then_some((label, c.key))
            })
            .collect(),
    )
}

#[path = "portable_controls.rs"]
mod portable;
pub(super) use portable::{describe_portable, portable_changes, revise_portable};

fn inspect(name: &str, side: char, effect: &Effect, profile: &DeviceProfile) -> Controls {
    if let Some(raw) = &effect.payload {
        return payload_controls(name, side, effect, raw).unwrap_or_default();
    }
    if name == "Even-Vibe" && profile.control_groups(name).is_none() {
        return reviewed::even_vibe(side, effect).unwrap_or_default();
    }
    profile
        .control_groups(name)
        .map_or_else(Controls::new, |groups| objects(name, effect, groups))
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
    let mut matches = inspect(&bank.algorithm, side, effect, profile);
    if let Some(label) = guarded::requested(bank) {
        let control = guarded::binding(
            &bank.algorithm,
            label,
            effect,
            profile.control_groups(&bank.algorithm).unwrap_or_default(),
        )
        .context("unverified H90 guarded selector field")?;
        ensure!(
            matches.insert(label, control).is_none(),
            "ambiguous H90 guarded selector"
        );
    }
    for (label, value) in &bank.controls {
        if let ControlValue::Measured { measured, position } = value {
            ensure!(
                !matches.contains_key(label.as_str())
                    && matches!(bank.reference, Some(Reference::Pinned(_))),
                "a measured H90 point requires a unique field and pinned reference"
            );
            measured::apply(
                effect,
                side,
                &bank.algorithm,
                label,
                profile,
                *measured,
                *position,
            )?;
        }
    }
    let edits = bank.controls.iter().filter(|(_,v)| !matches!(v,ControlValue::Measured {..})).map(|(label, value)| {
        let control = matches.get(label.as_str()).with_context(||
            format!("no editable native H90 control {side}.{label} on this reference. Check editable_controls"))?;
        Ok((control, control.value(value)?))
    }).collect::<Result<Vec<_>>>()?;
    apply_controls(effect, &bank.algorithm, &matches, edits)
}

fn apply_controls(
    effect: &mut Effect,
    algorithm: &str,
    matches: &Controls,
    edits: Vec<(&Control, f32)>,
) -> Result<()> {
    if algorithm == "Stutter"
        && edits
            .iter()
            .any(|(c, v)| c.key == "TRIGMODE-obj" && c.original != *v)
    {
        ensure!(
            !edits
                .iter()
                .any(|(c, v)| matches!(c.key, "CHANCE-obj" | "ENVSENS-obj") && c.original != *v),
            "change H90 Stutter Trigger Mode independently of its amounts"
        );
    }
    // A selector changed in the same draft cannot invalidate an amount.
    for (control, _) in &edits {
        if let Some((selector, label)) = control.requires {
            let selector_field = matches.get(selector).context("missing H90 selector")?;
            ensure!(
                !edits
                    .iter()
                    .any(|(entry, next)| entry.key == selector_field.key
                        && *next != selector_field.original),
                "H90 {} requires {selector} {label}",
                control.key
            );
        }
    }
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
                if matches!(control.range, Range::Measured { tested,.. } if tested == control.original)
                {
                    covered.remove(&(name, label));
                    continue;
                }
                let value = control
                    .range
                    .endpoints()
                    .into_iter()
                    .find(|v| *v as f32 != control.original && control.range.accepts(*v))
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
                    Encoding::Object | Encoding::Positioned(_) | Encoding::ObjectInteger => {
                        by_object += 1;
                        let row = expected.effects[index]
                            .objects
                            .iter_mut()
                            .find(|o| o.name == control.key)
                            .context("missing H90 object")?;
                        if let Encoding::Positioned(points) = control.encoding {
                            let pos = row
                                .properties
                                .iter_mut()
                                .find(|p| (p.0, p.1) == (1, 1))
                                .context("missing H90 position")?;
                            pos.2 = point(&points, value as f32)
                                .context("unverified H90 position")?
                                .to_bits();
                        }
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
