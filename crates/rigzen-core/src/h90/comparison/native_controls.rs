//! Read-only comparison of effect knobs in an independently identified
//! native program and working reply. It cannot produce parameter writes.
use super::{Program, Working, checked_control};
use crate::h90::{
    builder::Effect,
    models::{BOOK, Book},
    profile::{self, text},
    source::PropertyValue,
    sysex::Control,
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

mod choices;
#[cfg(test)]
mod tests;
pub(in crate::h90) use choices::{menu, object_menus};

const GROUP: u32 = 6;

/// Reviewable schema only. An entry binds the saved field to both the
/// working key and object at one group-six index on the supported firmware.
/// An absent saved field is explicitly unresolved, never a zero.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::h90) struct Profiles {
    version: u8,
    firmware: String,
    pub(in crate::h90) effects: BTreeMap<String, Layout>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::h90) struct Layout {
    pub(in crate::h90) code: u32,
    pub(in crate::h90) product: Option<String>,
    pub(in crate::h90) version: Option<String>,
    pub(in crate::h90) controls: Vec<Knob>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::h90) struct Knob {
    pub(in crate::h90) object: String,
    pub(in crate::h90) key: Option<String>,
    pub(in crate::h90) kind: Kind,
    pub(in crate::h90) saved: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::h90) enum Kind {
    Float,
    Integer,
}

static PROFILES: LazyLock<Profiles> = LazyLock::new(|| profile::active("native_profiles"));

/// A detached file must account for the complete saved object set. The
/// VocalShift Solo buttons have working addresses but no saved objects.
/// Keep all three unmapped in comparisons, including after a rebuild.
pub(in crate::h90) fn portable_objects(name: &str, effect: &Effect) -> Result<()> {
    let layout = PROFILES
        .effects
        .get(name)
        .context("unknown H90 object algorithm")?;
    let mut working_only = BTreeSet::new();
    if name == "VocalShift" {
        ensure!(
            layout.code == 0 && layout.controls.len() == 36,
            "unverified H90 VocalShift layout"
        );
        working_only.extend([
            ("SoloA-obj", "Solo A"),
            ("SoloB-obj", "Solo B"),
            ("SoloC-obj", "Solo C"),
        ]);
    }
    ensure!(
        layout.matches(effect, None, name)
            && effect.objects.len() + working_only.len() == layout.controls.len(),
        "incomplete H90 object layout for {name}"
    );
    for knob in &layout.controls {
        let Some(key) = knob.saved.as_deref() else {
            ensure!(
                knob.kind == Kind::Integer
                    && working_only.remove(&(
                        knob.object.as_str(),
                        knob.key.as_deref().unwrap_or_default()
                    )),
                "missing saved H90 field binding"
            );
            continue;
        };
        let object = effect
            .objects
            .iter()
            .find(|o| o.name == key)
            .with_context(|| format!("missing saved H90 object {key}"))?;
        let kind = if knob.kind == Kind::Float { 1 } else { 3 };
        ensure!(
            object
                .properties
                .iter()
                .any(|&(id, ty, _)| id == 0 && ty == kind),
            "wrong saved type for {name} {key}"
        );
    }
    ensure!(
        working_only.is_empty(),
        "unexpected H90 working-only object"
    );
    Ok(())
}

impl Profiles {
    pub(in crate::h90) fn validate(&self, book: &Book) -> Result<()> {
        ensure!(
            self.version == 1 && self.firmware == crate::firmware::H90 && !self.effects.is_empty(),
            "unsupported H90 native profile"
        );
        for (name, layout) in &self.effects {
            ensure!(
                text(name)
                    && name != book.thru.name
                    && book.code(layout.code).is_none()
                    && (1..=36).contains(&layout.controls.len())
                    && layout.product.is_some() == layout.version.is_some()
                    && layout.product.as_deref().is_none_or(text)
                    && layout.version.as_deref().is_none_or(text),
                "invalid H90 native layout for {name}"
            );
            let mut objects = BTreeSet::new();
            let mut keys = BTreeSet::new();
            let mut saved = BTreeSet::new();
            for row in &layout.controls {
                ensure!(
                    text(&row.object)
                        && objects.insert(&row.object)
                        && row
                            .key
                            .as_deref()
                            .is_some_and(|key| text(key) && keys.insert(key)),
                    "missing or ambiguous H90 working identity in {name}"
                );
                let Some(key) = row.saved.as_deref() else {
                    continue;
                };
                // Unmapped fields stay unresolved. Never derive a saved key from
                // a working knob number or an unrelated JSON property.
                let matched = if layout.product.is_none() {
                    key == row.object
                } else {
                    row.key.as_deref() == Some(key)
                        || row.object.strip_suffix("-obj") == Some(key)
                        || (matches!(
                            name.as_str(),
                            "CrushStation" | "EQ Compressor" | "PitchFuzz" | "Sculpt"
                        ) && row.object == "threshold-obj"
                            && row.key.as_deref() == Some("threshold")
                            && key == "gthr")
                };
                ensure!(
                    text(key) && saved.insert(key) && matched,
                    "invalid or duplicate H90 saved key in {name}"
                );
            }
        }
        Ok(())
    }
}

/// Use only with a complete layout accepted by legacy_knobs. The index
/// binds an independently reviewed numeric range to its exact saved key.
pub(in crate::h90) fn legacy_field(
    name: &str,
    index: u32,
    key: &str,
) -> Option<(&'static str, bool)> {
    let row = PROFILES.effects.get(name)?.controls.get(index as usize)?;
    (row.saved.as_deref() == Some(key)).then_some((&row.object, row.kind == Kind::Integer))
}

/// A timed or measured object must match its registered layout, including
/// the algorithm code. Named objects do not all use the same code.
pub(in crate::h90) fn object_float(name: &str, effect: &Effect, index: u32, object: &str) -> bool {
    PROFILES.effects.get(name).is_some_and(|layout| {
        effect.payload.is_none()
            && layout.matches(effect, None, name)
            && layout.controls.get(index as usize).is_some_and(|field| {
                field.kind == Kind::Float
                    && field.object == object
                    && field.saved.as_deref() == Some(object)
            })
    })
}

/// An exercise-only selector is deliberately absent from object_menus.
/// A saved draft can reproduce only one of the reviewed ordinal pairs.
pub(in crate::h90) fn guarded_object(
    name: &str,
    effect: &Effect,
    index: u32,
) -> Option<&'static str> {
    let layout = PROFILES.effects.get(name)?;
    (effect.payload.is_none() && effect.code == 0 && layout.matches(effect, None, name))
        .then(|| PROFILES.menu_object(name, index))?
}

/// Read-only object identities for a fully identified legacy payload.
/// The offline editor applies separate side, domain and controller gates.
pub(in crate::h90) fn legacy_knobs(
    name: &str,
    effect: &Effect,
    fields: &Map<String, Value>,
) -> Option<BTreeMap<&'static str, &'static str>> {
    let layout = PROFILES.effects.get(name)?;
    if PROFILES.version != 1
        || PROFILES.firmware != crate::firmware::H90
        || !layout.matches(effect, Some(fields), name)
    {
        return None;
    }
    let mut keys = BTreeMap::new();
    let mut objects = BTreeSet::new();
    for row in &layout.controls {
        // Play Speed is a separate working object on this Looper. It
        // neither addresses a numbered knob nor has a known saved key.
        if (
            name,
            row.object.as_str(),
            row.key.as_deref(),
            row.saved.as_ref(),
        ) == ("Looper", "playspeed-obj", Some("playspeed"), None)
        {
            continue;
        }
        // TriceraChorus replaces one of the numbered knobs with two
        // envelope objects. Env Mix still has no verified saved key.
        // Require the legacy envelope pair to be present and preserve
        // both fields without inferring a conversion or an assignment.
        if name == "TriceraChorus"
            && row.object == "envm-obj"
            && row.key.as_deref() == Some("envmix")
            && row.saved.is_none()
        {
            fields.get("enve")?.as_f64()?;
            fields.get("enve_denormalized_pretaper")?.as_f64()?;
            if fields.contains_key("envm") || fields.contains_key("envmix") {
                return None;
            }
            continue;
        }
        let saved = row.saved.as_deref()?;
        let key = row.key.as_deref()?;
        let value = fields.get(saved)?.as_f64()?;
        if !row.kind.accepts(value) || !objects.insert(&row.object) {
            return None;
        }
        if (row.object.as_str(), key, saved) == ("shape-obj", "shape", "shape")
            && row.kind == Kind::Integer
            && (0.0..=2.).contains(&value)
        {
            continue;
        }
        if (name, row.object.as_str(), key, saved)
            == ("Sculpt", "stereo_mode-obj", "stereomode", "stereo_mode")
            && row.kind == Kind::Integer
            && matches!(value, 0.0 | 1.0)
            && !fields.contains_key("stereomode")
        {
            continue;
        }
        if (row.object.as_str(), key, saved) == ("Quant-obj", "Quant", "Quant")
            && row.kind == Kind::Integer
            // Only explicit decimal zeroes can be edited as Off. Missing
            // legacy values do not establish an unused switch.
            && (value == 1.0 || matches!(name, "Diatonic" | "Quadravox") && value == 0.0 && fields[saved].is_f64())
        {
            continue;
        }
        if row.kind != Kind::Float {
            return None;
        }
        if name == "UltraTap"
            && matches!(
                (row.object.as_str(), key, saved),
                ("fdbk-obj", "feedback", "fdbk")
                    | ("pedal-obj", "Manual Chop", "pedal")
                    | ("wdth-obj", "width", "wdth")
            )
            && !fields.contains_key(key)
            && !fields.contains_key(&row.object)
        {
            continue;
        }
        if (name, row.object.as_str(), key, saved)
            == ("TriceraChorus", "envr-obj", "envrate", "envr")
        {
            if fields.contains_key("envrate") || keys.insert(saved, row.object.as_str()).is_some() {
                return None;
            }
            continue;
        }
        if (row.object.as_str(), key, saved) == ("pedal-obj", "Manual Shift", "pedal")
            && (-1.0..=1.0).contains(&value)
        {
            continue;
        }
        if matches!(
            (row.object.as_str(), key, saved),
            ("pedal-obj", "Manual Mod", "pedal") | ("threshold-obj", "threshold", "gthr")
        ) {
            continue;
        }
        let token = row.object.strip_prefix("tjknobs-knob")?;
        let number = token.parse::<u8>().ok()?;
        if !(1..=10).contains(&number)
            || token != number.to_string()
            || key != saved
            || keys.insert(saved, row.object.as_str()).is_some()
        {
            return None;
        }
    }
    (keys.len() == 10).then_some(keys)
}

impl Layout {
    pub(in crate::h90) fn knob(&self, number: u8, key: &str) -> bool {
        (1..=10).contains(&number)
            && self.controls.iter().any(|row| {
                row.object == format!("tjknobs-knob{number}")
                    && row.kind == Kind::Float
                    && row.key.as_deref() == Some(key)
                    && row.saved.as_deref() == Some(key)
            })
    }

    fn matches(&self, effect: &Effect, fields: Option<&Map<String, Value>>, name: &str) -> bool {
        self.code == effect.code && self.matches_fields(effect, fields, name)
    }

    fn matches_fields(
        &self,
        effect: &Effect,
        fields: Option<&Map<String, Value>>,
        name: &str,
    ) -> bool {
        match (fields, &self.product, &self.version) {
            (Some(f), Some(product), Some(version)) => {
                f.get("algorithm_name").and_then(Value::as_str) == Some(name)
                    && f.get("product_id").and_then(Value::as_str) == Some(product)
                    && f.get("version").and_then(Value::as_str) == Some(version)
            }
            (None, None, None) => !effect.objects.is_empty(),
            _ => false,
        }
    }

    fn read(
        &self,
        bank: u32,
        effect: &Effect,
        fields: Option<&Map<String, Value>>,
        controls: &mut BTreeMap<u32, &Control>,
        modes: &BTreeMap<[u32; 3], BTreeMap<u32, u32>>,
        rows: &mut Rows,
    ) {
        let mut used = BTreeSet::new();
        for (i, knob) in self.controls.iter().enumerate() {
            let address = [bank, GROUP, i as u32];
            let row = controls.remove(&address[2]);
            let key = knob.saved.as_deref();
            used.extend(key);
            let Some(row) = row else {
                rows.unmapped(Some(address), key, "missing_working_knob");
                continue;
            };
            if knob.key != row.key || knob.object != row.object {
                rows.unmapped(Some(address), key, "wrong_key_or_object");
                continue;
            }
            let Some(actual) = knob.kind.working(&row.value) else {
                rows.unmapped(Some(address), key, "wrong_working_type");
                continue;
            };
            let Some(key) = key else {
                rows.unmapped += 1;
                rows.data
                    .push(json!({"address":address,"key":null,"status":"unmapped",
                    "reason":"no_saved_knob","working_key":row.key,"object":row.object,
                    "label":row.label,"working":row.value}));
                continue;
            };
            let mut linked = BTreeMap::new();
            let saved = if let Some(fields) = fields {
                fields.get(key).and_then(Value::as_f64)
            } else {
                let Some(object) = effect.objects.iter().find(|o| o.name == key) else {
                    rows.unmapped(Some(address), Some(key), "missing_saved_object");
                    continue;
                };
                let mode = modes.get(&address);
                for &(id, _, word) in &object.properties {
                    let property = match id {
                        1 => "position",
                        2 => "subdivision",
                        _ => continue,
                    };
                    let current = mode.and_then(|m| m.get(&id).copied());
                    let value = |n| {
                        if id == 1 {
                            f64::from(f32::from_bits(n))
                        } else {
                            f64::from(n)
                        }
                    };
                    linked.insert(
                        property,
                        Linked {
                            saved: value(word),
                            working: current.map(value),
                            status: match current {
                                Some(n) if n == word => "exact",
                                Some(_) => "mismatch",
                                None => "unmapped",
                            },
                        },
                    );
                }
                object
                    .properties
                    .iter()
                    .find(|(id, _, _)| *id == 0)
                    .and_then(|&(_, kind, bits)| match (kind, knob.kind) {
                        (1, Kind::Float) => Some(f32::from_bits(bits).into()),
                        (3, Kind::Integer) => Some((bits as i32).into()),
                        _ => None,
                    })
            };
            let Some(value) = saved.filter(|v| knob.kind.accepts(*v)) else {
                rows.unmapped(Some(address), Some(key), "missing_or_invalid_saved_knob");
                continue;
            };
            let synced = effect
                .properties
                .get(&4)
                .is_some_and(|p| p.scalar == PropertyValue::Integer(1))
                && modes.get(&address).and_then(|m| m.get(&4)) == Some(&1);
            rows.compare(row, key, value, actual, linked, synced);
        }
        for object in &effect.objects {
            if !used.contains(object.name.as_str()) {
                rows.unmapped(None, None, "unregistered_saved_object");
            }
        }
    }
}

/// This alternate code is reviewed for working edits after a complete B
/// recall only. Keep the saved-file editor and prior recall reports unchanged.
pub(in crate::h90) fn live_variant(
    effect: &Effect,
    fields: Option<&Map<String, Value>>,
    name: &str,
    bank: u32,
    controls: &[Control],
) -> Result<Option<Vec<Value>>> {
    if (name, bank, effect.code) != ("Tape Echo", 1, 5964546) {
        return Ok(None);
    }
    let layout = PROFILES
        .effects
        .get(name)
        .context("missing H90 legacy control layout")?;
    ensure!(
        PROFILES.version == 1
            && PROFILES.firmware == crate::firmware::H90
            && layout.code == 5964548
            && layout.matches_fields(effect, fields, name)
            && layout.controls.len() == 10
            && effect.objects.is_empty(),
        "unrecognized H90 legacy control layout"
    );
    let mut knobs = BTreeMap::new();
    for row in controls.iter().filter(|r| r.address[..2] == [bank, GROUP]) {
        ensure!(
            knobs.insert(row.address[2], row).is_none(),
            "duplicate H90 knob address"
        );
    }
    let mut rows = Rows::default();
    layout.read(
        bank,
        effect,
        fields,
        &mut knobs,
        &BTreeMap::new(),
        &mut rows,
    );
    ensure!(
        knobs.is_empty()
            && rows.exact + rows.precision == 10
            && rows.unmapped == 0
            && rows.mismatches == 0,
        "incomplete H90 legacy knob match"
    );
    Ok(Some(rows.data))
}

impl Kind {
    fn accepts(self, n: f64) -> bool {
        match self {
            Self::Float => (n as f32).is_finite() && (n == 0. || n as f32 != 0.),
            Self::Integer => n.fract() == 0. && (i32::MIN as f64..=i32::MAX as f64).contains(&n),
        }
    }

    fn working(self, v: &Value) -> Option<f64> {
        let n = v.as_f64()?;
        (self.accepts(n)
            && match self {
                Self::Float => v.is_f64() && n == f64::from(n as f32),
                Self::Integer => v.is_i64(),
            })
        .then_some(n)
    }
}

#[derive(serde::Serialize)]
struct Linked {
    saved: f64,
    working: Option<f64>,
    status: &'static str,
}

#[derive(Default)]
struct Rows {
    data: Vec<Value>,
    exact: usize,
    precision: usize,
    normalized: usize,
    mismatches: usize,
    unmapped: usize,
    scalar_matches: usize,
    scalar_mismatches: usize,
    linked_mismatches: usize,
    linked_unmapped: usize,
}

impl Rows {
    fn unmapped(&mut self, address: Option<[u32; 3]>, key: Option<&str>, reason: &str) {
        self.unmapped += 1;
        self.data
            .push(json!({"address":address,"key":key,"status":"unmapped","reason":reason}));
    }

    fn compare(
        &mut self,
        row: &Control,
        key: &str,
        saved: f64,
        actual: f64,
        linked: BTreeMap<&str, Linked>,
        synced: bool,
    ) {
        let scalar = if saved == actual {
            "exact"
        } else if row.value.is_f64() && f64::from(saved as f32) == actual {
            "precision"
        } else {
            "mismatch"
        };
        let different = linked.values().any(|v| v.status == "mismatch");
        let missing = linked.values().any(|v| v.status == "unmapped");
        self.scalar_matches += usize::from(scalar != "mismatch");
        self.scalar_mismatches += usize::from(scalar == "mismatch");
        self.linked_mismatches += usize::from(different);
        self.linked_unmapped += usize::from(missing);
        let status = if scalar == "mismatch" || different {
            self.mismatches += 1;
            "mismatch"
        } else if missing {
            self.unmapped += 1;
            "unmapped"
        } else if scalar == "precision" {
            self.precision += 1;
            "precision"
        } else {
            self.exact += 1;
            "exact"
        };
        let mut result = json!({"address":row.address,"key":key,"status":status,
            "scalar_status":scalar,"saved":saved,"working":actual,"linked":linked});
        // Identify which representation changed without accepting a near
        // value, deriving tempo from a knob or guessing a missing position.
        if status == "mismatch" {
            let exact = |name| linked.get(name).is_some_and(|v| v.status == "exact");
            let mismatch = |name| linked.get(name).is_some_and(|v| v.status == "mismatch");
            let reason = if scalar == "mismatch" && (different || missing) {
                "scalar_and_linked_difference"
            } else if scalar == "mismatch"
                && synced
                && exact("subdivision")
                && linked["subdivision"].saved != 0.
            {
                "synced_scalar_with_matching_subdivision"
            } else if scalar == "mismatch" && exact("position") {
                "scalar_with_matching_position"
            } else if scalar == "mismatch" {
                "scalar_difference"
            } else if mismatch("position") && mismatch("subdivision") {
                "position_and_subdivision_difference"
            } else if mismatch("position") {
                "position_difference"
            } else {
                "subdivision_difference"
            };
            result["reason"] = reason.into();
            if scalar == "mismatch" && row.value.is_f64() && saved == f64::from(saved as f32) {
                result["adjacent_float"] = json!(
                    (saved as f32).next_up() == actual as f32
                        || (saved as f32).next_down() == actual as f32
                );
            }
        } else if missing {
            result["reason"] = "missing_linked_value".into();
        }
        self.data.push(result);
    }

    fn counts(&self) -> Value {
        json!({"exact":self.exact,"precision":self.precision,"normalized":self.normalized,
            "mismatches":self.mismatches,"unmapped":self.unmapped})
    }

    fn include(&mut self, other: &Self) {
        self.exact += other.exact;
        self.precision += other.precision;
        self.normalized += other.normalized;
        self.mismatches += other.mismatches;
        self.unmapped += other.unmapped;
        self.scalar_matches += other.scalar_matches;
        self.scalar_mismatches += other.scalar_mismatches;
        self.linked_mismatches += other.linked_mismatches;
        self.linked_unmapped += other.linked_unmapped;
    }
}

fn side_rows(saved: &Program, working: &Working, side: char, name: &str) -> Result<Rows> {
    let bank = u32::from(side == 'B');
    let effect = Effect::read(saved, bank as usize)?;
    let mut rows = Rows::default();
    let mut controls = BTreeMap::new();
    for row in &working.controls {
        if row.address[..2] == [bank, GROUP] {
            ensure!(
                controls.insert(row.address[2], row).is_none(),
                "duplicate H90 working knob address"
            );
        }
    }
    let fields = saved.algorithm_data.get(&side);
    if let Some(model) = BOOK.named(name)
        && let Some(fields) = fields
        && model.code == effect.code
        && fields.get("algorithm_name").and_then(Value::as_str) == Some(name)
        && fields.get("product_id").and_then(Value::as_str) == Some(model.product)
        && fields.get("version").and_then(Value::as_str) == Some(model.version)
    {
        for (index, field) in model.controls.iter().enumerate() {
            let address = [bank, GROUP, index as u32];
            controls.remove(&address[2]);
            match checked_control(saved, working, side, index, field) {
                Ok((row, _, value)) => {
                    let Some(number) = fields.get(field.key).and_then(Value::as_f64) else {
                        rows.unmapped(Some(address), Some(field.key), "invalid_saved_value");
                        continue;
                    };
                    rows.compare(row, field.key, number, value.into(), BTreeMap::new(), false);
                }
                Err(reason) => rows.unmapped(Some(address), Some(field.key), reason),
            }
        }
    } else if let Some(layout) = PROFILES.effects.get(name)
        && layout.matches(&effect, fields, name)
    {
        layout.read(
            bank,
            &effect,
            fields,
            &mut controls,
            &working.tables.object_modes,
            &mut rows,
        );
    } else if controls.is_empty()
        && !(matches!(name, "Thru" | "Mute")
            && effect.code == 0
            && fields.is_none()
            && effect.objects.is_empty())
    {
        rows.unmapped(None, None, "unknown_effect_layout");
    }
    for row in controls.values() {
        rows.unmapped(Some(row.address), None, "unregistered_working_knob");
    }
    Ok(rows)
}

/// The caller binds the firmware and both algorithm references through
/// the target directory. An incomplete report is diagnostic evidence only.
pub(in crate::h90) fn native_controls(
    saved: &Program,
    working: &Working,
    names: [&str; 2],
) -> Result<Value> {
    ensure!(
        PROFILES.version == 1 && PROFILES.firmware == crate::firmware::H90,
        "unsupported H90 comparison profile"
    );
    ensure!(
        saved.id.as_ref() == Some(&working.id)
            && saved.name == working.name
            && saved.preset_ids == working.preset_ids
            && saved.preset_labels == working.preset_labels
            && saved.preset_ids.len() == 2
            && saved.preset_labels.len() == 2,
        "H90 working identity differs from the saved program"
    );
    let mut total = Rows::default();
    let mut sides = BTreeMap::new();
    for (side, name) in ['A', 'B'].into_iter().zip(names) {
        let rows = side_rows(saved, working, side, name)?;
        total.include(&rows);
        sides.insert(
            side,
            json!({"algorithm":name,"counts":rows.counts(),"controls":rows.data}),
        );
    }
    let matched = total.exact + total.precision + total.normalized;
    Ok(
        json!({"counts":total.counts(),"sides":sides,"matched":matched,
        "scalar_matches":total.scalar_matches,"scalar_mismatches":total.scalar_mismatches,
        "linked_mismatches":total.linked_mismatches,"linked_unmapped":total.linked_unmapped,
        "knobs":matched + total.mismatches + total.unmapped,
        "complete":total.unmapped == 0 && total.mismatches == 0,
        "hardware_verified":false,"working_write_allowed":false}),
    )
}
