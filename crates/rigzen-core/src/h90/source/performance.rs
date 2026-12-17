//! The writable subset of validated H90 sources. Keep normalized endpoint
//! edits separate from native effect values and from the hardware transport.
use super::{Algorithm, Definition, Mapping, Scalar};
use crate::h90::models::{BOOK, Kind, Target, Variation};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Range {
    start: f64,
    end: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mix {
    cc: u8,
    start: f64,
    end: f64,
}

fn endpoint(value: f64) -> Result<Scalar> {
    ensure!(
        (0.0..=1.0).contains(&value),
        "expected a normalized endpoint from 0 to 1"
    );
    Ok(Scalar::Float(f64::from(value as f32)))
}

fn update(value: &mut Scalar, new: f64) -> Result<()> {
    let checked = endpoint(new)?;
    // Keep the exact original representation for unchanged endpoints.
    if checked.normalized()? != value.normalized()? {
        *value = checked;
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Remove {
    remove_cc: u8,
}

#[derive(Clone, Copy)]
pub(super) enum Extended {
    Expression,
    Mix {
        choices: &'static [u8],
        remove: Option<u8>,
    },
}

impl Extended {
    pub(super) fn forms(self) -> Vec<Value> {
        let mut range = json!({"start":{"min":0,"max":1},"end":{"min":0,"max":1}});
        match self {
            Self::Expression => vec![range],
            Self::Mix { choices, remove } => {
                range["cc"] = json!({"choices":choices});
                let mut forms = vec![range];
                if let Some(old) = remove {
                    forms.push(json!({"remove_cc":{"choices":[old]}}));
                }
                forms
            }
        }
    }
}

impl Algorithm {
    /// Only an existing reviewed expression or an unambiguous Mix position.
    /// A protected CC (including CC 0) is never treated as a missing mapping.
    pub(super) fn extensions(&self, side: char) -> BTreeMap<String, Extended> {
        let mut forms = BTreeMap::new();
        let Some(model) = BOOK.code(self.code) else {
            return forms;
        };
        for target in model.mappings.iter().filter(|t| t.sides.contains(&side)) {
            let found = self
                .assignments
                .iter()
                .enumerate()
                .find(|(_, m)| m.knob == target.knob);
            let item = found.filter(|(_, m)| m.control == target.key);
            match target.variation {
                Some(Variation::ExpressionRange)
                    if item.is_some_and(|(_, m)| m.kind == "expression") =>
                {
                    forms.insert(
                        format!("{side}.{}.expression", target.key),
                        Extended::Expression,
                    );
                }
                Some(Variation::MixRange) => {
                    let remove = match item {
                        None if found.is_none()
                            && !self.assignments.iter().any(|m| m.kind == "midi_cc") =>
                        {
                            None
                        }
                        Some((i, m))
                            if m.kind == "midi_cc"
                                && m.cc.is_some_and(|c| target.editable_cc.contains(&c)) =>
                        {
                            // Additions use the first entry. Only offer removal where
                            // the inverse can restore the original order.
                            if i == 0 && self.assignments.len() > 1 {
                                m.cc
                            } else {
                                None
                            }
                        }
                        _ => continue,
                    };
                    forms.insert(
                        format!("{side}.{}.midi_cc", target.key),
                        Extended::Mix {
                            choices: &target.editable_cc,
                            remove,
                        },
                    );
                }
                _ => {}
            }
        }
        forms
    }

    pub(super) fn mix(&self, side: char) -> Option<&'static Target> {
        BOOK.code(self.code)?
            .mappings
            .iter()
            .find(|t| t.kind == Kind::Midi && t.sides.contains(&side))
    }

    fn collect(&self, side: char, out: &mut BTreeMap<String, Value>) {
        let edit_endpoints = BOOK.code(self.code).is_some_and(|m| m.edit_endpoints);
        for m in &self.assignments {
            let row = match m.kind.as_str() {
                "hot_switch" if m.hot_switch == Some(2) => json!({"normalized_end":m.end}),
                "expression" if edit_endpoints => json!({"start":m.start,"end":m.end}),
                _ => continue,
            };
            out.insert(format!("{side}.{}.{}", m.control, m.kind), row);
        }
        let Some(mapping) = self.mix(side) else {
            return;
        };
        let key = mapping.key;
        let m = self.assignments.iter().find(|m| m.kind == "midi_cc");
        let editable = |m: &Mapping| m.cc.is_some_and(|v| mapping.editable_cc.contains(&v));
        let value = match m {
            Some(m) if editable(m) && !edit_endpoints => json!({"cc":m.cc}),
            Some(m) if editable(m) => {
                json!({"cc":m.cc,"start":m.start,"end":m.end})
            }
            None if edit_endpoints => Value::Null,
            _ => return,
        };
        out.insert(format!("{side}.{key}.midi_cc"), value);
    }

    fn revise(
        &mut self,
        side: char,
        address: &str,
        value: &Value,
        extra: Option<Extended>,
    ) -> Result<()> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct HotSwitch {
            normalized_end: f64,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Number {
            cc: u8,
        }
        ensure!(value.is_object(), "expected complete H90 mapping fields");
        if value.get("remove_cc").is_some() {
            let request: Remove = serde_json::from_value(value.clone())?;
            ensure!(
                matches!(extra,Some(Extended::Mix{remove:Some(cc),..}) if cc==request.remove_cc),
                "expected the current removable Mix CC"
            );
            self.assignments.remove(0);
            return Ok(());
        }
        let edit_endpoints =
            extra.is_some() || BOOK.code(self.code).is_some_and(|m| m.edit_endpoints);
        let midi = self.mix(side);
        let cc = |value: u8| -> Result<u8> {
            let allowed = &midi.context("unsupported Mix mapping")?.editable_cc;
            ensure!(
                allowed.contains(&value),
                "unsupported Mix CC, expected one of {allowed:?}"
            );
            Ok(value)
        };
        let fields = self
            .assignments
            .iter_mut()
            .find(|m| format!("{}.{}", m.control, m.kind) == address);
        if let Some(m) = fields {
            match m.kind.as_str() {
                "hot_switch" if m.hot_switch == Some(2) => {
                    let field: HotSwitch = serde_json::from_value(value.clone())?;
                    update(&mut m.end, field.normalized_end)?;
                }
                "expression" if edit_endpoints => {
                    let field: Range = serde_json::from_value(value.clone())?;
                    update(&mut m.start, field.start)?;
                    update(&mut m.end, field.end)?;
                }
                "midi_cc" if !edit_endpoints => {
                    let field: Number = serde_json::from_value(value.clone())?;
                    m.cc = Some(cc(field.cc)?);
                }
                "midi_cc" => {
                    let field: Mix = serde_json::from_value(value.clone())?;
                    m.cc = Some(cc(field.cc)?);
                    update(&mut m.start, field.start)?;
                    update(&mut m.end, field.end)?;
                }
                _ => bail!("unsupported H90 assignment change"),
            }
        } else {
            let mix = self.mix(side).context("Mix mapping requires side A")?;
            ensure!(
                edit_endpoints
                    && address == format!("{}.midi_cc", mix.key)
                    && !self.assignments.iter().any(|m| m.knob == mix.knob),
                "unsupported new assignment"
            );
            let field: Mix = serde_json::from_value(value.clone())?;
            self.assignments.insert(
                0,
                Mapping {
                    knob: mix.knob,
                    control: mix.key.into(),
                    kind: "midi_cc".into(),
                    hot_switch: None,
                    source_code: None,
                    cc: Some(cc(field.cc)?),
                    start: endpoint(field.start)?,
                    end: endpoint(field.end)?,
                },
            );
        }
        Ok(())
    }
}

impl Definition {
    pub(crate) fn performance_controls(&self) -> BTreeMap<String, Value> {
        let mut controls = BTreeMap::new();
        if let Some(a) = &self.a.algorithm {
            if BOOK
                .layout([a.code, self.b.algorithm.as_ref().map_or(0, |alg| alg.code)])
                .is_some_and(|s| s.source_routing_edit)
            {
                controls.insert("routing".into(), json!(self.routing));
            }
            a.collect('A', &mut controls);
        }
        if let Some(b) = &self.b.algorithm {
            b.collect('B', &mut controls);
        }
        controls
    }

    pub(crate) fn revise_performance(&mut self, key: &str, value: &Value) -> Result<()> {
        ensure!(
            self.performance_controls().contains_key(key),
            "unsupported H90 performance setting {key}"
        );
        if key == "routing" {
            let route = value.as_str().context("expected a routing name")?;
            ensure!(
                matches!(route, "series" | "parallel"),
                "expected series or parallel"
            );
            self.routing = route.into();
            return Ok(());
        }
        let (owner, field) = key.split_once('.').context("missing effect side")?;
        let (side, algorithm) = match owner {
            "A" => ('A', &mut self.a.algorithm),
            "B" => ('B', &mut self.b.algorithm),
            _ => bail!("invalid effect side"),
        };
        algorithm
            .as_mut()
            .context("missing effect")?
            .revise(side, field, value, None)
    }

    pub(super) fn vary_performance(&mut self, key: &str, value: &Value) -> Result<()> {
        let (side, bank) = match key.split_once('.').map(|p| p.0) {
            Some("A") => ('A', &mut self.a),
            Some("B") => ('B', &mut self.b),
            _ => return self.revise_performance(key, value),
        };
        if let Some(effect) = bank.algorithm.as_mut()
            && let Some(rule) = effect.extensions(side).get(key).copied()
            && !(value.get("cc").is_some() && value.as_object().is_some_and(|o| o.len() == 1))
        {
            let (_, field) = key.split_once('.').context("missing mapping address")?;
            return effect.revise(side, field, value, Some(rule));
        }
        self.revise_performance(key, value)
    }
}
