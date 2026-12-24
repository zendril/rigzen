//! Independent files for decimal and integer JSON layouts. The complete
//! saved shape and the exact assignment mirrors are required together.
//! This does not expand the native editor or enable transport controls.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Fields {
    decimal: Vec<String>,
    integer: Vec<String>,
    flags: Vec<String>,
}

/// Some saved expression and switch fields differ from the endpoints in
/// the controller table. Preserve both independently. This profile grants
/// no assignment operation, conversion rule or additional editable knob.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Preserved {
    side: char,
    code: u32,
    tempo_mode: bool,
    controllers: BTreeMap<String, Vec<u8>>,
    fields: Fields,
}

const HOT: &str = "alg-hotknob-obj";

impl Preserved {
    pub(super) fn validate(&self, name: &str, catalog: &Catalog) -> Result<()> {
        let (code, saved): (_, BTreeSet<_>) = if let Some(model) = catalog.book.named(name) {
            (model.code, model.controls.iter().map(|c| c.key).collect())
        } else {
            let layout = catalog
                .native
                .effects
                .get(name)
                .context("missing H90 saved layout")?;
            ensure!(layout.product.is_some(), "missing H90 JSON identity");
            (
                layout.code,
                layout
                    .controls
                    .iter()
                    .filter_map(|c| c.saved.as_deref())
                    .collect(),
            )
        };
        ensure!(
            self.code == code
                && matches!(self.side, 'A' | 'B')
                && !self.controllers.is_empty()
                && self.controllers.iter().all(|(key, inputs)| {
                    !inputs.is_empty()
                        && inputs.iter().collect::<BTreeSet<_>>().len() == inputs.len()
                        && if key == HOT {
                            inputs == &[2]
                        } else {
                            saved.contains(key.as_str()) && inputs.iter().all(|&id| id <= 5)
                        }
                }),
            "invalid H90 preserved controller layout for {name}"
        );
        self.fields.validate(
            name,
            saved.into_iter(),
            &Keys::new(),
            &BTreeSet::new(),
            &Keys::new(),
            &Keys::new(),
        )
    }
}

pub(super) fn preserved(name: &str, side: char, effect: &Effect, fields: &Payload) -> bool {
    let Some(Profile::Preserved { preserved: p }) = PROFILES.get(name) else {
        return false;
    };
    if side != p.side
        || effect.code != p.code
        || tempo_mode(effect) != Some(p.tempo_mode)
        || !effect.objects.is_empty()
        || !p.fields.matches(fields)
        || fields.iter().any(|(key, value)| {
            ["_start_exp", "_end_exp", "_hot_switch"]
                .iter()
                .any(|suffix| key.ends_with(suffix))
                && !value.as_f64().is_some_and(|n| (0.0..=1.).contains(&n))
        })
    {
        return false;
    }
    let mut targets: BTreeMap<_, _> = if let Some(model) = registered(name, effect, fields) {
        registered_knobs(model, side)
            .into_iter()
            .map(|(i, key)| (key, format!("tjknobs-knob{i}")))
            .collect()
    } else if let Some(keys) = crate::h90::comparison::legacy_knobs(name, effect, fields) {
        keys.into_iter()
            .map(|(key, target)| (key, target.to_owned()))
            .collect()
    } else {
        return false;
    };
    targets.insert(HOT, HOT.to_owned());
    let mut expected = BTreeSet::new();
    for (key, inputs) in &p.controllers {
        let Some(target) = targets.get(key.as_str()) else {
            return false;
        };
        for &input in inputs {
            if !expected.insert((target.as_str(), input)) {
                return false;
            }
        }
    }
    effect.assignments.iter().all(|row| {
        legacy::source(row).is_some_and(|id| expected.remove(&(row.target.as_str(), id)))
    }) && expected.is_empty()
}

impl Fields {
    pub(super) fn validate<'a>(
        &self,
        name: &str,
        saved: impl Iterator<Item = &'a str>,
        controls: &Keys,
        integers: &BTreeSet<String>,
        expression: &Keys,
        hot_switch: &Keys,
    ) -> Result<()> {
        let numeric = |key: &str| self.decimal.iter().chain(&self.integer).any(|k| k == key);
        let mut keys = BTreeSet::new();
        ensure!(
            self.decimal
                .iter()
                .chain(&self.integer)
                .chain(&self.flags)
                .all(|k| !k.is_empty()
                    && k.bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
                    && !matches!(
                        k.as_str(),
                        "product_id" | "preset_name" | "version" | "algorithm_name"
                    )
                    && keys.insert(k))
                && ["tsyn", "slow_mode"]
                    .iter()
                    .all(|k| self.flags.iter().any(|s| s == k))
                && saved.into_iter().all(numeric)
                && controls
                    .values()
                    .all(|k| self.integer.contains(k) == integers.contains(k) && numeric(k))
                && expression.values().all(|k| ["start_exp", "end_exp"]
                    .iter()
                    .all(|s| self.decimal.contains(&format!("{k}_{s}"))))
                && hot_switch
                    .values()
                    .all(|k| numeric(&format!("{k}_hot_switch"))),
            "invalid H90 independent JSON fields for {name}"
        );
        Ok(())
    }

    fn matches(&self, fields: &Payload) -> bool {
        fields.len() == 4 + self.decimal.len() + self.integer.len() + self.flags.len()
            && ["algorithm_name", "product_id", "version", "preset_name"]
                .iter()
                .all(|&k| fields.get(k).is_some_and(Value::is_string))
            && self
                .decimal
                .iter()
                .all(|k| fields.get(k).is_some_and(Value::is_f64))
            && self
                .integer
                .iter()
                .all(|k| fields.get(k).is_some_and(Value::is_i64))
            && self
                .flags
                .iter()
                .all(|k| fields.get(k).is_some_and(Value::is_boolean))
            && fields.get("slow_mode") == Some(&Value::Bool(false))
            && fields.get("tsyn") == Some(&Value::Bool(false))
    }
}

pub(super) fn matches(name: &str, side: char, effect: &Effect, fields: &Payload) -> bool {
    let Some(Profile::Json {
        portable: Some(schema),
        expression,
        hot_switch_2,
        ..
    }) = PROFILES.get(name)
    else {
        return false;
    };
    if !schema.matches(fields)
        || effect.assignments.len() != expression.len() + hot_switch_2.len()
        || crate::h90::comparison::native_controls::legacy_knobs(name, effect, fields).is_none()
    {
        return false;
    }
    // Every record must rebuild exactly from its own saved endpoints. Require
    // a bijection even if a duplicate endpoint would sound the same.
    let mut required: BTreeSet<_> = expression
        .values()
        .chain(hot_switch_2.values())
        .map(String::as_str)
        .collect();
    effect.assignments.iter().all(|row| {
        expression_target(row, side, expression, fields)
            .or_else(|| switch_target(row, hot_switch_2, fields))
            .is_some_and(|key| required.remove(key))
    }) && required.is_empty()
        && effect
            .payload
            .as_deref()
            .is_some_and(|raw| payload_controls(name, side, effect, raw).is_some())
}
