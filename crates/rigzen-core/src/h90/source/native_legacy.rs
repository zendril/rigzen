//! Additional offline fields identified in complete saved/working pairs.
//! Preserve every controller byte. A source identifier here is only an
//! opaque discriminator and cannot be used to construct a new assignment.
use super::*;
use crate::h90::{
    comparison::{legacy_field, legacy_knobs, menu},
    install::numeric_domain,
};

#[cfg(test)]
#[path = "native_legacy_tests.rs"]
mod tests;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Layout {
    side: char,
    code: u32,
    #[serde(default)]
    tempo_mode: bool,
    #[serde(default)]
    payload_sync: bool,
    controllers: BTreeMap<String, Vec<u8>>,
    /// Ordered X, Y and Z references. These are preserved, never editable.
    switch_references: Option<[String; 3]>,
    /// Additional saved decimal metadata for a complete, read-only layout.
    /// A missing declaration keeps the test-only layout library dependent.
    taper_metadata: Option<Vec<String>>,
    #[serde(default)]
    preserved_expression: Vec<String>,
    #[serde(default)]
    preserved_switch: Vec<String>,
    #[serde(default)]
    selectors: BTreeMap<String, i32>,
    #[serde(default)]
    fields: Keys,
    /// Only these exact fields use measured working bounds. A layout
    /// with either tempo flag set never offers the ordinary fields.
    #[serde(default)]
    independent: BTreeMap<String, u32>,
    #[serde(default)]
    measured: BTreeMap<String, u32>,
    /// Unresolved companion fields. Never eligible for an ordinary save.
    #[serde(default)]
    test_only: BTreeMap<String, u32>,
    /// Saved decimal token to working integer index and label. Require
    /// both the exact payload layout and the reviewed ordered menu.
    #[serde(default)]
    menus: BTreeMap<String, (u32, String)>,
}

static LAYOUTS: LazyLock<BTreeMap<String, Layout>> =
    LazyLock::new(|| crate::h90::profile::active("native_legacy"));

pub(in crate::h90) const SWITCH_KEYS: [&str; 3] = ["x_switch", "y_switch", "z_switch"];

pub(super) fn complete(name: &str, side: char, effect: &Effect, fields: &Payload) -> bool {
    let Some(layout) = LAYOUTS.get(name) else {
        return false;
    };
    // The full native layout is checked separately. A reference can only
    // name the profiled scalar at this exact switch and must survive edits.
    SWITCH_KEYS
        .iter()
        .enumerate()
        .all(|(i, &key)| match &layout.switch_references {
            None => !fields.contains_key(key),
            Some(keys) => {
                fields.get(key).and_then(Value::as_str) == Some(keys[i].as_str())
                    && fields.get(&keys[i]).is_some_and(Value::is_number)
            }
        })
        && (layout.test_only.is_empty() || layout.complete_taper(name, side, effect, fields))
}

pub(super) fn validate_profile(
    input: Sections<'_>,
    catalog: &Catalog,
    displays: &BTreeMap<String, display::Display>,
    profiles: &BTreeMap<String, Profile>,
) -> Result<()> {
    let layouts = input.read::<BTreeMap<String, Layout>>("native_legacy")?;
    ensure!(!layouts.is_empty(), "empty H90 legacy layouts");
    for trial in &catalog.live.positions {
        if let Some(grid) = &trial.grid_trial {
            let name = trial.algorithm;
            let key = grid.key;
            let profile = layouts
                .get(name)
                .context("missing H90 position grid layout")?;
            ensure!(
                !profile.tempo_mode
                    && profile.payload_sync == grid.payload_sync
                    && profile.test_only.is_empty()
                    && !profile.controllers.contains_key(key)
                    && !profile.selectors.contains_key(key)
                    && !profile.fields.values().any(|saved| saved == key)
                    && !profile.independent.contains_key(key)
                    && !profile.measured.contains_key(key)
                    && !profile.menus.contains_key(key)
                    && !profile
                        .preserved_expression
                        .iter()
                        .chain(&profile.preserved_switch)
                        .any(|saved| saved == key),
                "invalid H90 isolated position field {name}.{key}"
            );
        }
    }
    for (name, p) in &layouts {
        let layout = catalog
            .native
            .effects
            .get(name)
            .context("missing H90 legacy layout")?;
        ensure!(
            layout.product.is_some()
                && layout.code == p.code
                && matches!(p.side, 'A' | 'B')
                && (!(p.tempo_mode || p.payload_sync) || p.fields.is_empty()),
            "incompatible H90 legacy effect {name}"
        );
        let float = |key: &str| {
            layout
                .controls
                .iter()
                .any(|r| r.kind == NativeKind::Float && r.saved.as_deref() == Some(key))
        };
        if let Some(keys) = &p.switch_references {
            ensure!(
                (p.test_only.is_empty() || p.taper_metadata.is_some())
                    && keys.iter().collect::<BTreeSet<_>>().len() == keys.len()
                    && keys
                        .iter()
                        .all(|k| float(k) && !SWITCH_KEYS.contains(&k.as_str())),
                "invalid H90 switch references for {name}"
            );
        }
        if let Some(extra) = &p.taper_metadata {
            ensure!(
                !p.test_only.is_empty()
                    && p.switch_references.is_some()
                    && extra.iter().collect::<BTreeSet<_>>().len() == extra.len()
                    && extra.iter().all(|key| matches!(
                        key.as_str(),
                        "instrument" | "olvl" | "routing_type"
                    ) && !float(key)),
                "invalid preserved H90 taper metadata for {name}"
            );
        }
        for (key, ids) in &p.controllers {
            ensure!(
                !ids.is_empty()
                    && ids.iter().collect::<BTreeSet<_>>().len() == ids.len()
                    && ids.iter().all(|&id| match key.as_str() {
                        HOT => id == 2,
                        INPUT => id == 3 && !p.test_only.is_empty(),
                        OUTPUT => matches!(id, 3 | 5),
                        _ => id <= 5 && float(key),
                    }),
                "invalid H90 controller for {name}.{key}"
            );
        }
        ensure!(
            p.preserved_switch.iter().all(|k| !p.test_only.is_empty()
                || p.controllers.contains_key(k)
                || p.independent.contains_key(k))
                && p.preserved_switch
                    .iter()
                    .chain(&p.preserved_expression)
                    .chain(p.selectors.keys())
                    .all(|k| float(k)),
            "invalid H90 legacy mirror or selector in {name}"
        );
        let mut labels = BTreeSet::new();
        let mut keys = BTreeSet::new();
        let mut editable = |label: &str, key: &str| {
            labels.insert(label.to_owned())
                && keys.insert(key.to_owned())
                && !p.controllers.contains_key(key)
                && !p.selectors.contains_key(key)
                && (p.independent.contains_key(key)
                    || !p
                        .preserved_expression
                        .iter()
                        .chain(&p.preserved_switch)
                        .any(|k| k == key))
        };
        for (label, key) in &p.fields {
            let domain = if name == "Rotary" {
                catalog.book.named(name).is_some_and(|m| {
                    m.code != p.code
                        && matches!(key.as_str(), "mmis" | "tone" | "dmod" | "smod")
                        && m.controls.iter().any(|f| f.name == label && f.key == key)
                })
            } else {
                displays.get(name).is_some_and(|d| unconditional(d, label))
            };
            ensure!(
                domain && float(key) && editable(label, key),
                "invalid H90 legacy field {name}.{label}"
            );
        }
        for (key, &index) in &p.independent {
            let d = catalog
                .live
                .numeric(name, index)
                .context("unknown H90 legacy numeric domain")?;
            ensure!(
                layout
                    .controls
                    .get(index as usize)
                    .is_some_and(|r| r.kind == NativeKind::Float && r.saved.as_ref() == Some(key))
                    && editable(d.label, key),
                "invalid H90 independent numeric control {name}.{key}"
            );
        }
        for (key, &index) in &p.measured {
            let (label, _) = measured(name, index, key).context("unknown H90 measured scalar")?;
            ensure!(
                !p.tempo_mode
                    && !p.payload_sync
                    && layout.controls.get(index as usize).is_some_and(|r| r.kind
                        == NativeKind::Float
                        && r.saved.as_ref() == Some(key))
                    && editable(label, key),
                "invalid measured H90 control {name}.{key}"
            );
        }
        for (key, (index, label)) in &p.menus {
            ensure!(
                catalog.live.menu(name, *index, label).is_some()
                    && layout.controls.get(*index as usize).is_some_and(|r| r.kind
                        == NativeKind::Integer
                        && r.saved.as_ref() == Some(key))
                    && editable(label, key),
                "invalid H90 legacy menu {name}.{label}"
            );
        }
        ensure!(
            keys.is_empty() != p.test_only.is_empty(),
            "ambiguous H90 legacy control set in {name}"
        );
        for (key, &index) in &p.test_only {
            ensure!(
                !p.controllers.contains_key(key)
                    && !p.selectors.contains_key(key)
                    && layout.controls.get(index as usize).is_some_and(|r| r.kind
                        == NativeKind::Float
                        && r.saved.as_ref() == Some(key))
                    && catalog
                        .live
                        .numeric(name, index)
                        .is_some_and(|d| d.widget == 31),
                "invalid H90 taper test control {name}.{key}"
            );
        }
        if let Some(Profile::Json { fields, codes, .. }) = profiles.get(name)
            && codes.contains(&p.code)
        {
            ensure!(
                fields
                    .iter()
                    .all(|(label, key)| p.fields.get(label) == Some(key)
                        || p.preserved_expression.contains(key)
                        || p.independent.get(key).is_some_and(|i| catalog
                            .live
                            .numeric(name, *i)
                            .is_some_and(|d| d.label == label))),
                "conflicting H90 saved bindings for {name}"
            );
        }
    }
    Ok(())
}

const HOT: &str = "alg-hotknob-obj";
const INPUT: &str = "alg-in-gain-obj";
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

pub(super) fn controller_header(record: &Record) -> Option<u8> {
    let b = &record.data;
    let id = b[4];
    let class = match id {
        0..=2 => 2,
        3..=5 => 5,
        _ => return None,
    };
    (b[..16] == [0, 0, 3, 0, id, 0, 0, 0, 255, 255, 255, 255, 0, class, 0, 0]
        && b[16..20] == 0_f32.to_le_bytes()
        && b[20..24] == 1_f32.to_le_bytes())
    .then_some(id)
}

pub(super) fn source(record: &Record) -> Option<u8> {
    let b = &record.data;
    let id = controller_header(record)?;
    let (ok, range) = match record.target.as_str() {
        HOT => (record.kind == 0 && id == 2, 0.0..=1.0),
        INPUT | OUTPUT => (record.kind == 0 && matches!(id, 3 | 5), -60.0..=12.0),
        _ => (record.kind == 1, 0.0..=1.0),
    };
    (ok && b[24..]
        .as_chunks::<4>()
        .0
        .iter()
        .all(|n| range.contains(&f32::from_le_bytes(*n))))
    .then_some(id)
}

type Candidate = (&'static str, &'static str, Range);

/// These are direct saved decimal fields. Admit only the exact other
/// scalar observed in a repeat and reversal. Never infer an operating
/// range from the linear position widget or its text.
fn measured(name: &str, index: u32, key: &str) -> Option<(&'static str, Range)> {
    let (label, min, max, tested) = match (name, index, key) {
        ("Octaver", 2, "fzmx") => ("Oct-Fuzz Mix", 0., 100., 75.),
        ("Sculpt", 1, "bdmx") => ("Band Mix", 0., 100., 25.),
        ("TremoloVerb", 5, "dpth") => ("Stereo Depth", 0., 200., 50.),
        ("Synthonizer", 6, "acka") => ("Attack A", 0., 20., 15.),
        ("Synthonizer", 7, "ackb") => ("Attack B", 0., 10., 7.5),
        ("RingMod", 2, "dpth") => ("Pitch", -1200., 1200., 600.),
        ("CrushStation", 4, "octv") => ("Octaves", 0., 400., 100.),
        ("HarModulator", 2, "pcha") => ("Pitch A", 0., 72., 18.),
        ("HarModulator", 3, "pchb") => ("Pitch B", 0., 72., 18.),
        _ => return None,
    };
    Some((label, Range::Measured { min, max, tested }))
}

/// Only after keys() verified the full controller layout and both
/// endpoint tokens. An assignment to this object always disqualifies it.
pub(super) fn preserved(name: &str, key: &str, field: &str) -> bool {
    let Some(p) = LAYOUTS.get(name) else {
        return false;
    };
    if !p.independent.contains_key(key) || p.controllers.contains_key(key) {
        return false;
    }
    match field.strip_prefix(key) {
        Some("_start_exp" | "_end_exp") => p.preserved_expression.iter().any(|k| k == key),
        Some("_hot_switch") => p.preserved_switch.iter().any(|k| k == key),
        _ => false,
    }
}

impl Effect {
    /// Independent legacy fields on a checked controller layout. This is
    /// only an identity check for a position trial, never a numeric domain.
    pub(in crate::h90) fn position_fields(
        &self,
        name: &str,
        side: char,
        fields: &Payload,
    ) -> Option<BTreeMap<&'static str, &'static str>> {
        let profile = LAYOUTS.get(name)?;
        if profile.tempo_mode
            || !profile.test_only.is_empty()
            || fields.values().any(|v| v.is_object() || v.is_array())
        {
            return None;
        }
        // Check all layout discriminators, preserved endpoints, selectors
        // and controller records, including mappings on other knobs.
        keys(name, side, self, fields)?;
        let raw = std::str::from_utf8(self.payload.as_deref()?).ok()?;
        let mut objects = legacy_knobs(name, self, fields)?;
        objects.retain(|&key, object| {
            let prefix = format!("{}_", key.trim_end_matches('_'));
            // A synchronized payload is never a general source of position
            // trials. Only a separately declared field can be considered,
            // with both saved and working effect tempo modes off.
            (!profile.payload_sync
                || crate::h90::profile::LIVE.positions.iter().any(|p| {
                    p.algorithm == name
                        && p.grid_trial
                            .as_ref()
                            .is_some_and(|grid| grid.payload_sync && grid.key == key)
                }))
                && !profile.controllers.contains_key(key)
                && !profile.selectors.contains_key(key)
                && !fields.contains_key(*object)
                && !fields
                    .keys()
                    .any(|other| other != key && other.starts_with(&prefix))
                && fields[key].is_f64()
                && number_token(raw, key).is_ok()
        });
        (!objects.is_empty()).then_some(objects)
    }
}

impl Layout {
    fn complete_taper(&self, name: &str, side: char, effect: &Effect, fields: &Payload) -> bool {
        let Some(extra) = &self.taper_metadata else {
            return false;
        };
        let Some(knobs) = legacy_knobs(name, effect, fields) else {
            return false;
        };
        // Each saved knob has its own decimal companion. Never calculate
        // either scalar from the other or offer them as editable controls.
        let common = [
            "bypa_normal",
            "expression_pedal",
            "in1_sens",
            "in2_sens",
            "out1_sens",
            "out2_sens",
            "killdry",
            "preset_mix",
            "tmpv",
        ];
        let metadata = 4 + SWITCH_KEYS.len() + 4 + common.len() + extra.len();
        fields.len()
            == metadata
                + 2 * knobs.len()
                + 2 * self.preserved_expression.len()
                + self.preserved_switch.len()
            && fields.get("preset_name").is_some_and(Value::is_string)
            && fields.get("bypt_normal").is_some_and(Value::is_i64)
            && fields.get("bypa").is_some_and(Value::is_boolean)
            && fields.get("slow_mode") == Some(&Value::Bool(false))
            && common
                .into_iter()
                .chain(extra.iter().map(String::as_str))
                .all(|key| fields.get(key).is_some_and(Value::is_f64))
            && self.preserved_expression.iter().all(|key| {
                ["start_exp", "end_exp"].into_iter().all(|suffix| {
                    fields
                        .get(&format!("{key}_{suffix}"))
                        .is_some_and(Value::is_f64)
                })
            })
            && self.preserved_switch.iter().all(|key| {
                fields
                    .get(&format!("{key}_hot_switch"))
                    .is_some_and(Value::is_f64)
            })
            && self
                .test_only
                .values()
                .all(|&i| effect.taper_point(name, side, i).is_some())
    }

    fn candidates(&'static self, name: &str) -> Option<Vec<Candidate>> {
        let mut result = Vec::new();
        if !(self.tempo_mode || self.payload_sync) {
            for (label, key) in &self.fields {
                result.push((label.as_str(), key.as_str(), range(name, label, key)?));
            }
        }
        for (key, &index) in &self.independent {
            let (_, integer) = legacy_field(name, index, key)?;
            let (_, _, label, widget, min, max, unit) = numeric_domain(name, index)?;
            if integer || !matches!(widget, 1 | 31) {
                return None;
            }
            if (name, index, key.as_str()) == ("Sculpt", 7, "pspk") {
                result.push((label, key, Range::Points([-100., 100.], unit)));
                continue;
            }
            result.push((
                label,
                key,
                Range::Observed {
                    min: min.into(),
                    max: max.into(),
                    unit,
                    whole: widget == 31,
                },
            ));
        }
        for (key, &index) in &self.measured {
            let (label, range) = measured(name, index, key)?;
            result.push((label, key, range));
        }
        for (key, (index, label)) in &self.menus {
            let (object, true) = legacy_field(name, *index, key)? else {
                return None;
            };
            let options = menu(name, *index, object, label)?;
            result.push((label, key, Range::Menu(options)));
        }
        Some(result)
    }
}

pub(super) fn keys(
    name: &str,
    side: char,
    effect: &Effect,
    fields: &Payload,
) -> Option<Vec<Candidate>> {
    let profile = LAYOUTS.get(name)?;
    if profile.side != side
        || profile.code != effect.code
        || tempo_mode(effect)? != profile.tempo_mode
        || fields.get("tsyn")?.as_bool()? != profile.payload_sync
        || !matches!(fields.get("slow_mode")?, Value::Bool(false))
            && fields["slow_mode"].as_f64() != Some(0.)
        || fields.get("brake").is_some_and(|v| v.as_f64() != Some(0.))
    {
        return None;
    }
    let objects = legacy_knobs(name, effect, fields)?;
    let candidates = profile.candidates(name)?;
    let editable = |key: &str| candidates.iter().any(|&(_, field, _)| field == key);

    for (key, &selector) in &profile.selectors {
        if !objects.contains_key(key.as_str())
            || fields.get(key)?.as_f64()? != f64::from(selector)
            || editable(key)
        {
            return None;
        }
    }
    // A legacy endpoint can remain even after the separate assignment
    // disappears. Require all observed mirrors and never edit their targets.
    let raw = std::str::from_utf8(effect.payload.as_deref()?).ok()?;
    let mirror = |key: &str, suffix: &str| {
        if !objects.contains_key(key) || editable(key) && !profile.independent.contains_key(key) {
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
        if profile.test_only.is_empty() && !profile.independent.contains_key(key) {
            profile.controllers.get(key)?;
        }
        mirror(key, "hot_switch")?;
    }
    let mut expected = BTreeSet::new();
    for (key, ids) in &profile.controllers {
        let target = match key.as_str() {
            HOT => HOT,
            INPUT | OUTPUT => {
                let PropertyValue::Float(gain) =
                    effect.properties.get(&u32::from(key == OUTPUT))?.scalar
                else {
                    return None;
                };
                if !(-60.0..=12.0).contains(&gain) {
                    return None;
                }
                if key == INPUT { INPUT } else { OUTPUT }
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
    for &(_, key, _) in &candidates {
        if profile.controllers.contains_key(key) {
            return None;
        }
        if let Some((index, _)) = profile.menus.get(key) {
            let (object, _) = legacy_field(name, *index, key)?;
            if objects.contains_key(key)
                || !fields.get(key)?.is_f64()
                || fields.contains_key(object)
            {
                return None;
            }
        } else if !objects.contains_key(key) {
            let alias = match (name, key) {
                ("PitchFlex", "pedal") => "Manual Shift",
                ("UltraTap", "fdbk") => "feedback",
                ("UltraTap", "wdth") => "width",
                (_, "gthr")
                    if legacy_field(name, *profile.independent.get(key)?, key)?.0
                        == "threshold-obj" =>
                {
                    "threshold"
                }
                _ => return None,
            };
            if fields.contains_key(alias)
                || fields.contains_key(&format!("{alias}-obj"))
                || fields.contains_key(&format!("{key}-obj"))
            {
                return None;
            }
        } else if fields.contains_key(objects[key]) {
            return None;
        }
    }
    expected.is_empty().then_some(candidates)
}

impl Effect {
    /// Read the exact two saved tokens on a checked layout. The companion
    /// is an opaque observation. It is neither a position nor a conversion.
    pub(in crate::h90) fn taper_point(
        &self,
        name: &str,
        side: char,
        index: u32,
    ) -> Option<(&'static str, f64, f64)> {
        let layout = LAYOUTS.get(name)?;
        let (key, _) = layout.test_only.iter().find(|(_, i)| **i == index)?;
        let (_, _, _, 31, min, max, _) = numeric_domain(name, index)? else {
            return None;
        };
        let raw = self.payload.as_deref()?;
        let fields = Buffer::algorithm(raw).ok()?;
        if !keys(name, side, self, &fields)?.is_empty()
            || fields.values().any(|v| v.is_object() || v.is_array())
            || !self.objects.is_empty()
        {
            return None;
        }
        let objects = legacy_knobs(name, self, &fields)?;
        let source = std::str::from_utf8(raw).ok()?;
        let token = |k: &str| {
            number_token(source, k).ok()?;
            let v = fields.get(k)?;
            let n = v.as_f64()?;
            (v.is_f64() && (n == 0. || n as f32 != 0.) && (-100.0..=12000.0).contains(&n))
                .then_some(n)
        };
        for (&k, &object) in &objects {
            let taper = format!("{k}_denormalized_pretaper");
            token(&taper)?;
            token(k)?;
            if fields.contains_key(object) {
                return None;
            }
            let prefix = format!("{}_", k.trim_end_matches('_'));
            for field in fields
                .keys()
                .filter(|f| f.as_str() != k && f.starts_with(&prefix))
            {
                if field != &taper
                    && !(layout.preserved_expression.iter().any(|v| v == k)
                        && matches!(field.strip_prefix(k), Some("_start_exp" | "_end_exp")))
                    && !(layout.preserved_switch.iter().any(|v| v == k)
                        && field.strip_prefix(k) == Some("_hot_switch"))
                {
                    return None;
                }
            }
        }
        let previous = token(key)?;
        let companion = token(&format!("{key}_denormalized_pretaper"))?;
        ((min..=max).contains(&(previous as f32)) && objects.contains_key(key.as_str()))
            .then_some((key, previous, companion))
    }

    /// Private copy for a single explicit offline hypothesis. This does not
    /// produce a NativeDraft or enter editable_controls.
    pub(in crate::h90) fn preserved_taper_test(
        &mut self,
        name: &str,
        side: char,
        index: u32,
        next: f32,
    ) -> Option<&'static str> {
        let (key, previous, _) = self.taper_point(name, side, index)?;
        let (_, _, _, 31, min, max, _) = numeric_domain(name, index)? else {
            return None;
        };
        if !(min..=max).contains(&next) || next.fract() != 0. || previous as f32 == next {
            return None;
        }
        replace_number(self.payload.as_mut()?, key, json!(f64::from(next))).ok()?;
        Some(key)
    }
}
