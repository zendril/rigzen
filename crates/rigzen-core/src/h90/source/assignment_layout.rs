//! Removal on a fully checked legacy layout. Opaque sources can be
//! preserved or explicitly removed. Their headers cannot create a new
//! controller, retarget it or imply a particular pedal or switch.
use super::*;
use crate::h90::comparison::native_controls::{Kind as NativeKind, Layout};
use display::{DISPLAY, Domain};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Bound {
    index: u32,
    pub(super) key: &'static str,
    side: char,
    #[serde(default)]
    setting: bool,
    /// A direct decimal field, with whole-number requests only. Neither
    /// display conversion nor a position curve is available from this rule.
    raw: Option<Domain>,
}

impl Bound {
    pub(super) fn validate(
        &self,
        layout: &Value,
        native: &Layout,
        name: &str,
        label: &str,
    ) -> Result<()> {
        let key = self.key;
        ensure!(
            matches!(self.side, 'A' | 'B')
                && layout["side"] == json!(self.side)
                && layout["controllers"][key].is_array()
                && layout["selectors"].get(key).is_none()
                && (!(self.setting || self.raw.is_some())
                    || (layout["tempo_mode"] != true && layout["payload_sync"] != true))
                && self.raw.as_ref().is_none_or(|raw| !self.setting
                    && matches!(raw, Domain::Number {
                        min:0., max:99. | 100., integer:true, unit:Some(unit), step:None, requires:None
                    } if unit == "raw")
                    && ["preserved_expression", "preserved_switch"].iter().all(|field| {
                        layout[*field].as_array().is_none_or(|keys| !keys.iter().any(|k| k == key))
                    }))
                && native.controls.get(self.index as usize).is_some_and(|row| {
                    row.saved.as_deref() == Some(key)
                        && row.key.as_deref() == Some(key)
                        && row.kind == NativeKind::Float
                        && row.object.starts_with("tjknobs-knob")
                }),
            "invalid H90 controller layout {name}.{label}"
        );
        Ok(())
    }
}

struct Group {
    records: Vec<Record>,
    mirrors: Vec<String>,
    key: &'static str,
    setting: Option<&'static Domain>,
}

impl Group {
    fn kind(&self) -> Option<Kind> {
        if self.records.len() != 1 {
            return None;
        }
        match self.mirrors.len() {
            1 => Some(Kind::HotSwitch),
            2 => Some(Kind::Expression),
            _ => None,
        }
    }
}

// A saved endpoint is not a disposable annotation. Only remove it when
// both the complete canonical mapping and every mirror agree exactly.
fn mirrors(
    key: &'static str,
    object: &str,
    side: char,
    raw: &str,
    fields: &serde_json::Map<String, Value>,
    records: &[Record],
) -> Option<Vec<String>> {
    let prefix = format!("{key}_");
    let mut present = fields
        .keys()
        .filter(|k| k.starts_with(&prefix))
        .collect::<BTreeSet<_>>();
    let mut confirmed = vec![];
    if present.is_empty() {
        return Some(confirmed);
    }
    let knob = object.strip_prefix("tjknobs-knob")?.parse().ok()?;
    for kind in [Kind::Expression, Kind::HotSwitch] {
        let binding = Binding {
            knob,
            key,
            kind,
            sides: vec![side],
            editable_cc: vec![],
            variation: None,
        };
        for record in records {
            let value = existing(record, kind);
            let Ok(mapping) = value.resolve_binding(&binding, side) else {
                continue;
            };
            if Record::from_mapping(&mapping).ok().as_ref() != Some(record) {
                continue;
            }
            let wanted = endpoints(key, &value);
            if !wanted.iter().any(|(label, _)| present.contains(label)) {
                continue;
            }
            for (k, v) in wanted {
                if !present.remove(&k) || number_token(raw, &k).is_err() {
                    return None;
                }
                let n = fields.get(&k)?.as_f64()?;
                if !(0.0..=1.0).contains(&n)
                    || (n as f32).to_bits() != v.to_bits()
                    || (n != 0. && v == 0.)
                {
                    return None;
                }
                confirmed.push(k);
            }
        }
    }
    present.is_empty().then_some(confirmed)
}

fn groups(effect: &Effect, name: &str, side: char) -> Option<BTreeMap<&'static str, Group>> {
    let raw = effect.payload.as_deref()?;
    let fields = Buffer::algorithm(raw).ok()?;
    if !native_edit::verified_layout(name, side, effect, &fields)
        || fields.values().any(|v| v.is_array() || v.is_object())
    {
        return None;
    }
    let keys = crate::h90::comparison::legacy_knobs(name, effect, &fields)?;
    let raw = std::str::from_utf8(raw).ok()?;
    let mut result = BTreeMap::new();
    for &(algorithm, label, ref rule) in RULES.iter() {
        let Rule::Existing(bound) = rule else {
            continue;
        };
        if algorithm != name || bound.side != side {
            continue;
        }
        let key = bound.key;
        let object = *keys.get(key)?;
        let records = effect
            .assignments
            .iter()
            .filter(|r| r.target == object)
            .cloned()
            .collect::<Vec<_>>();
        if records.is_empty()
            || !fields.get(key).is_some_and(Value::is_f64)
            || fields.contains_key(object)
            || number_token(raw, key).is_err()
        {
            continue;
        }
        let Some(mirrors) = mirrors(key, object, side, raw, &fields, &records) else {
            continue;
        };
        let ordinary = DISPLAY
            .get(name)
            .and_then(|m| m.controls.get(label))
            .filter(|d| {
                bound.setting
                    && matches!(
                        d,
                        Domain::Number { requires: None, .. } | Domain::Values { .. }
                    )
                    && fields[key].as_f64().is_some_and(|n| {
                        d.accepts_number(n) && d.accepts_number(f64::from(n as f32))
                    })
            });
        // Existing fractional values are preserved exactly until the
        // caller supplies a new setting. No companion may share this key.
        let setting = ordinary.or_else(|| {
            let raw @ Domain::Number { min, max, .. } = bound.raw.as_ref()? else {
                return None;
            };
            let value = fields[key].as_f64()?;
            let prefix = format!("{}_", key.trim_end_matches('_'));
            (mirrors.is_empty()
                && (*min..=*max).contains(&value)
                && effect.properties.get(&4)?.scalar == PropertyValue::Integer(0)
                && fields.get("tsyn")? == &Value::Bool(false)
                && fields.get("preset_name").is_some_and(Value::is_string)
                && !fields.keys().any(|k| k != key && k.starts_with(&prefix)))
            .then_some(raw)
        });
        result.insert(
            label,
            Group {
                records,
                mirrors,
                key,
                setting,
            },
        );
    }
    Some(result)
}

pub(super) fn available(
    effect: &Effect,
    name: &str,
    side: char,
) -> impl Iterator<Item = (String, String, Value)> {
    groups(effect, name, side)
        .unwrap_or_default()
        .into_iter()
        .map(|(label, group)| {
            let count = group.records.len();
            let mut info = json!({"kind":"existing_controllers","records":count,
            "remove":count==1,"remove_all":count>1,"restore":true,"working_write":false});
            if let Some(domain) = group.setting {
                info["setting_after_removal"] = json!(domain);
            }
            (group.records[0].target.clone(), label.to_owned(), info)
        })
}

struct Destination {
    key: &'static str,
    knob: u8,
    sources: Vec<(Kind, Record)>,
}

impl Destination {
    fn binding(&self, kind: Kind, side: char) -> Binding {
        Binding {
            knob: self.knob,
            key: self.key,
            kind,
            sides: vec![side],
            editable_cc: vec![],
            variation: None,
        }
    }

    fn add(&self, effect: &mut Effect, side: char, request: &Assignment) -> Result<()> {
        let (binding, source, mapping) = self
            .sources
            .iter()
            .find_map(|(kind, record)| {
                let binding = self.binding(*kind, side);
                let mapping = request.resolve_binding(&binding, side).ok()?;
                Some((binding, record, mapping))
            })
            .context("expected a verified H90 source on this effect")?;
        let record = Record::from_mapping(&mapping)?;
        ensure!(
            effect.assignments.contains(source)
                && source.kind == record.kind
                && source.data[..24] == record.data[..24]
                && !effect.assignments.iter().any(|r| r.target == record.target)
                && effect.assignments.len() < 128,
            "H90 source or proposed assignment target changed"
        );
        let raw = effect
            .payload
            .as_mut()
            .context("missing H90 controller payload")?;
        for (key, endpoint) in endpoints(self.key, request) {
            mirror(raw, &key, Some(endpoint))?;
        }
        let fields = Buffer::algorithm(raw)?;
        let decoded = existing(&record, binding.kind);
        ensure!(
            Record::from_mapping(&decoded.resolve_binding(&binding, side)?)? == record
                && mirrors(
                    self.key,
                    &record.target,
                    side,
                    std::str::from_utf8(raw)?,
                    &fields,
                    std::slice::from_ref(&record)
                )
                .is_some_and(|keys| !keys.is_empty()),
            "H90 new controller did not round trip"
        );
        effect.assignments.push(record);
        Ok(())
    }
}

// Reuse only an already verified source on this side and this example.
// Destination identity requires a separate native key and live numeric
// declaration. Never derive a new source from an opaque controller header.
fn destinations(
    effect: &Effect,
    name: &str,
    side: char,
) -> Option<BTreeMap<&'static str, Destination>> {
    let fields = Buffer::algorithm(effect.payload.as_deref()?).ok()?;
    let knobs = crate::h90::comparison::legacy_knobs(name, effect, &fields)?;
    let mut sources = Vec::new();
    for item in editable(name, side, effect).unwrap_or_default().values() {
        if matches!(item.target.kind, Kind::Expression | Kind::HotSwitch) {
            sources.push((item.target.kind, effect.assignments[item.index].clone()));
        }
    }
    for group in groups(effect, name, side).unwrap_or_default().into_values() {
        if let Some(kind) = group.kind() {
            sources.push((kind, group.records[0].clone()));
        }
    }
    if sources.is_empty() || effect.assignments.len() >= 128 {
        return None;
    }
    let known = vacant(name, side, effect).unwrap_or_default();
    let mut result = BTreeMap::new();
    for (label, key) in native_edit::independent_decimals(name, side, effect)? {
        let Some(object) = knobs.get(key) else {
            continue;
        };
        if known.contains_key(label)
            || effect.assignments.iter().any(|r| r.target == *object)
            || !crate::h90::profile::LIVE.domains.iter().any(|d| {
                d.algorithm == name
                    && d.label == label
                    && d.widget == 31
                    && crate::h90::comparison::legacy_field(name, d.index, key)
                        == Some((object, false))
            })
        {
            continue;
        }
        let knob = object.strip_prefix("tjknobs-knob")?.parse().ok()?;
        result.insert(
            label,
            Destination {
                key,
                knob,
                sources: sources.clone(),
            },
        );
    }
    Some(result)
}

pub(super) fn addable(
    effect: &Effect,
    name: &str,
    side: char,
) -> impl Iterator<Item = (String, Value)> {
    destinations(effect, name, side)
        .unwrap_or_default()
        .into_iter()
        .map(move |(label, d)| {
            let kinds = d
                .sources
                .iter()
                .map(|(kind, _)| d.binding(*kind, side).kind())
                .collect::<BTreeSet<_>>();
            (
                label.to_owned(),
                json!({"kinds":kinds,"add":true,"restore":true,"working_write":false,
            "normalized_endpoints":[0,1],"source":"existing_on_effect"}),
            )
        })
}

pub(super) fn named(
    effect: &Effect,
    name: &str,
    side: char,
    profile: &DeviceProfile,
) -> impl Iterator<Item = (String, String, Value)> {
    objects::bindings(effect, name, side, profile)
        .into_iter()
        .map(|(label, (key, domain))| {
            let count = effect
                .assignments
                .iter()
                .filter(|r| r.target == key)
                .count();
            let mut info = json!({"kind":"existing_controllers","records":count,
                "remove":count==1,"remove_all":count>1,"restore":true,"working_write":false});
            if let Some(domain) = domain {
                info["setting_after_removal"] = domain;
            }
            (key.to_owned(), label.to_owned(), info)
        })
}

fn remove(action: &Assignment, count: usize) -> bool {
    matches!(
        (action, count),
        (Assignment::Remove { remove: true }, 1)
            | (Assignment::RemoveAll { remove_all: true }, 2..)
    )
}

struct Removal {
    group: Group,
    value: Option<f32>,
}

impl Removal {
    fn apply(self, effect: &mut Effect) -> Result<()> {
        let raw = effect
            .payload
            .as_mut()
            .context("missing H90 controller payload")?;
        let target = &self.group.records[0].target;
        ensure!(
            effect
                .assignments
                .iter()
                .filter(|r| r.target == *target)
                .eq(&self.group.records),
            "H90 mapped target changed before removal"
        );
        effect.assignments.retain(|r| r.target != *target);
        for key in self.group.mirrors {
            mirror(raw, &key, None)?;
        }
        if let Some(value) = self.value {
            native_edit::replace_number(raw, self.group.key, json!(f64::from(value)))?;
        }
        Ok(())
    }
}

// Bind every removal to the full original layout before touching a record.
// Unrelated knob edits still see that layout. No caller supplies an index,
// a controller ID, an object key or an encoded endpoint.
pub(in crate::h90::source::tone::native) fn revise(
    effect: &mut Effect,
    side: char,
    bank: &Bank,
    profile: &DeviceProfile,
) -> Result<()> {
    let mut edits = bank.clone();
    let mut removals = Vec::new();
    let mut protected = Vec::new();
    let mut additions = Vec::new();
    if let Some(requested) = edits.assignments.as_mut() {
        ensure!(
            !requested.is_empty(),
            "expected at least one H90 assignment"
        );
        for (label, destination) in destinations(effect, &bank.algorithm, side).unwrap_or_default()
        {
            let Some(action) = requested.remove(label) else {
                continue;
            };
            ensure!(
                bank.reference.is_some(),
                "pin an H90 library example before adding an assignment"
            );
            match action {
                Assignment::Add { add } => additions.push((destination, add)),
                Assignment::Restore { restore: true } => (),
                _ => bail!("explicitly add a supported H90 assignment"),
            }
        }
        if effect.payload.is_none() {
            let objects = objects::bindings(effect, &bank.algorithm, side, profile);
            for (label, (key, setting)) in objects {
                let Some(action) = requested.remove(label) else {
                    continue;
                };
                ensure!(
                    bank.reference.is_some(),
                    "pin an H90 library example before controller removal"
                );
                if matches!(action, Assignment::Restore { restore: true }) {
                    continue;
                }
                let count = effect
                    .assignments
                    .iter()
                    .filter(|r| r.target == key)
                    .count();
                ensure!(
                    remove(&action, count),
                    "expected an explicit H90 removal of the matching set"
                );
                if setting.is_some() {
                    effect.assignments.retain(|r| r.target != key);
                } else {
                    // Keep the assignment in place during ordinary knob checks.
                    // A removal alone must not unlock a knob via another label.
                    ensure!(
                        !edits.controls.contains_key(label),
                        "no H90 knob domain after controller removal"
                    );
                    protected.push(key);
                }
            }
        }
        for (label, group) in groups(effect, &bank.algorithm, side).unwrap_or_default() {
            let Some(action) = requested.remove(label) else {
                continue;
            };
            ensure!(
                bank.reference.is_some(),
                "pin an H90 library example before controller removal"
            );
            match action {
                Assignment::Restore { restore: true } => continue,
                action if remove(&action, group.records.len()) => (),
                _ => bail!(
                    "unsupported H90 controller operation at {side}.{label}. Check editable_assignments"
                ),
            }
            let value = edits
                .controls
                .remove(label)
                .map(|setting| -> Result<f32> {
                    let domain = group
                        .setting
                        .context("no H90 knob domain after controller removal")?;
                    let ControlValue::Number(n) = setting else {
                        bail!("expected a numeric H90 knob")
                    };
                    ensure!(
                        domain.accepts_number(n)
                            && domain.accepts_number(f64::from(n as f32))
                            && (n == 0. || n as f32 != 0.),
                        "invalid H90 setting after controller removal"
                    );
                    Ok(n as f32)
                })
                .transpose()?;
            removals.push(Removal { group, value });
        }
        if requested.is_empty() {
            edits.assignments = None;
        }
    }
    replace(effect, side, &edits)?;
    if !edits.controls.is_empty() {
        native_edit::controls(effect, side, &edits, profile)?;
    }
    effect
        .assignments
        .retain(|r| !protected.contains(&r.target.as_str()));
    for removal in removals {
        removal.apply(effect)?;
    }
    for (destination, add) in additions {
        destination.add(effect, side, &add)?;
    }
    Ok(())
}
