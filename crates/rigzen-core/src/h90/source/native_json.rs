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
