//! Read-only observations, deliberately separate from the editable recipe.
//! Only name a discrete state if every entry has the proven native type.
use super::{
    SCENES, Snapshot, index,
    observations::{Observation, choice, read_only},
};
use crate::Rig;
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) struct Description {
    pub kind: &'static str,
    pub name: Option<&'static str>,
    pub recipe_covered: bool,
    model: Option<u32>,
    choices: Option<&'static [&'static str]>,
    reason: Option<&'static str>,
}

impl Description {
    pub fn label<'a>(&self, value: &'a Value) -> Option<&'a str> {
        if self.kind == "mic_selector" {
            mic(value)
        } else {
            choice(value, self.choices?)
        }
    }

    pub fn state(&self, value: &Value) -> Option<bool> {
        match self.kind {
            "bypass" => value.as_bool(),
            "switch" => switch(value),
            _ => None,
        }
    }
}

fn switch(v: &Value) -> Option<bool> {
    match v.get("float_value")?.as_f64()? {
        0.0 => Some(false),
        1.0 => Some(true),
        _ => None,
    }
}

// Only recognized, nonempty catalog selector strings are exposed. File
// paths, unknown text and free-form IR metadata are not dependencies by ID.
pub(super) fn mic(v: &Value) -> Option<&str> {
    v.get("string_value")?.as_str().filter(|s| {
        !s.trim().is_empty()
            && s.len() <= 256
            && !s.contains(['/', '\\', ':'])
            && !s.chars().any(char::is_control)
    })
}

fn native(v: &Value, kind: &str) -> Value {
    match v.get("string_value").and_then(Value::as_str) {
        Some(s) if !s.is_empty() && kind != "mic_selector" => json!({"string_redacted":true}),
        _ => v.clone(),
    }
}

impl Snapshot {
    pub(super) fn controls(&self) -> impl Iterator<Item = (&str, &[Value], bool)> {
        self.scene_controls
            .iter()
            .map(|(k, v)| (k.as_str(), &v[..], true))
            .chain(
                self.static_controls
                    .iter()
                    .map(|(k, v)| (k.as_str(), &v[..], false)),
            )
    }

    pub(super) fn describe(&self, address: &str, values: &[Value], scene: bool) -> Description {
        let (owner, field) = address.rsplit_once('.').unwrap_or((address, ""));
        let model = self.models.get(owner).copied();
        let mut info = Description {
            kind: "unresolved",
            name: None,
            model,
            recipe_covered: false,
            choices: None,
            reason: Some("unmapped_parameter"),
        };
        if field == "bypass" && values.len() == 8 && values.iter().all(Value::is_boolean) {
            info.kind = "bypass";
            info.name = Some("BYPASS");
            info.reason = None;
            return info;
        }
        if self
            .performance
            .parameters
            .get(address)
            .is_some_and(|p| p["dynamic"] == true || p["is_led"] == true)
        {
            info.reason = Some("dynamic_or_led_parameter");
            return info;
        }
        let uniform = !values.is_empty() && (scene || values.windows(2).all(|p| p[0] == p[1]));
        let layout_ok = matches!(values.len(), 1 | 8) && uniform;
        if let Some(p) = self.parameters.get(address) {
            info.name = Some(p.range.name);
            // Older recipes can describe uniform short tables. Only native
            // counts of one and eight can pass the independent staging guard.
            if uniform && p.display.iter().all(Option::is_some) {
                info.kind = "continuous";
                info.recipe_covered = true;
                info.reason = (!layout_ok).then_some("unsupported_static_count");
            } else {
                info.reason = Some(if !layout_ok {
                    "ambiguous_static_table"
                } else {
                    "invalid_value_or_type"
                });
            }
            return info;
        }
        let index = field
            .strip_prefix("param[")
            .and_then(|s| s.strip_suffix(']'))
            .and_then(|s| s.parse().ok());
        if let Some((n, i)) = model.and_then(super::evidence::count).zip(index)
            && i >= n
        {
            info.reason = Some("outside_catalog");
            return info;
        }
        if let Some(obs) = model.zip(index).and_then(|(m, i)| read_only(m, i)) {
            use Observation::*;
            info.reason = Some("invalid_value_or_type");
            match obs {
                Switch(name) => {
                    info.name = Some(name);
                    if layout_ok && values.iter().all(|v| switch(v).is_some()) {
                        info.kind = "switch";
                    }
                }
                Selector(name, choices) => {
                    info.name = Some(name);
                    if layout_ok && values.iter().all(|v| choice(v, choices).is_some()) {
                        info.kind = "selector";
                        info.choices = Some(choices);
                    }
                }
                Mic => {
                    info.name = Some("IR SELECTOR");
                    if layout_ok && values.iter().all(|v| mic(v).is_some()) {
                        info.kind = "mic_selector";
                    }
                }
                Raw(name, reason) => {
                    info.name = Some(name);
                    info.reason = Some(reason);
                }
            }
            if !layout_ok {
                info.reason = Some("ambiguous_static_table");
            }
            if info.kind != "unresolved" {
                info.reason = None;
            }
        }
        info
    }

    pub(crate) fn recipe_control(&self, address: &str) -> bool {
        if let Some(v) = self.scene_controls.get(address) {
            self.describe(address, v, true).recipe_covered
        } else {
            self.static_controls
                .get(address)
                .is_some_and(|v| self.describe(address, v, false).recipe_covered)
        }
    }

    fn patch(&self, selected: Option<char>) -> Result<Value> {
        let selected = selected.map(|c| index(&c.to_string())).transpose()?;
        let mut controls = BTreeMap::new();
        let mut omitted = Vec::new();
        let mut unresolved = Vec::new();
        let mut unknown_assignments = Vec::new();
        let mut dependencies = BTreeMap::new();
        for (addr, values, scene) in self.controls() {
            let info = self.describe(addr, values, scene);
            let mode = if info.kind == "bypass" {
                self.bypass_modes.get(addr).copied()
            } else {
                Some(scene)
            };
            if mode.is_none() {
                unknown_assignments.push(addr);
            }
            if !info.recipe_covered {
                omitted.push(addr);
            }
            if info.kind == "unresolved" {
                unresolved.push(addr);
            }
            let p = self.parameters.get(addr);
            let mut entry = json!({
                "kind":info.kind,"model":info.model,"name":info.name,
                "scene_mode":mode,"recipe_covered":info.recipe_covered,
                "unit":p.map(|p|p.range.unit), "reason":info.reason,
                "native_count":values.len()
            });
            if let Some(metadata) = self.performance.parameters.get(addr) {
                entry["metadata"] = metadata.clone();
            }
            // Scene tables for bypass are observations even when assignment
            // is unknown. Never infer a switch from an arbitrary 0 or 1.
            let value = |i: usize| -> Value {
                if let Some(state) = info.state(&values[i]) {
                    json!(state)
                } else if let Some(label) = info.label(&values[i]) {
                    json!(label)
                } else if info.recipe_covered {
                    json!(p.and_then(|p| p.display[i]))
                } else {
                    Value::Null
                }
            };
            if scene {
                let states: BTreeMap<_, _> = SCENES
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| selected.is_none_or(|s| s == *i))
                    .map(|(i, c)| (*c, value(i)))
                    .collect();
                let raw: BTreeMap<_, _> = SCENES
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| selected.is_none_or(|s| s == *i))
                    .map(|(i, c)| (*c, native(&values[i], info.kind)))
                    .collect();
                entry["values"] = json!(states);
                entry["native_values"] = json!(raw);
            } else if !values.is_empty() {
                entry["shared"] = value(0);
                if values.windows(2).all(|p| p[0] == p[1]) {
                    entry["native_shared"] = native(&values[0], info.kind);
                } else {
                    entry["native_table"] = json!(
                        values
                            .iter()
                            .map(|v| native(v, info.kind))
                            .collect::<Vec<_>>()
                    );
                }
            }
            if info.kind == "mic_selector" {
                let selectors: std::collections::BTreeSet<_> = values
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| !scene || selected.is_none_or(|s| s == *i))
                    .filter_map(|(_, v)| mic(v))
                    .collect();
                dependencies.insert(addr, selectors);
            }
            controls.insert(addr, entry);
        }

        let mut gaps = self.performance.gaps.clone();
        gaps.extend([
            "full_topology",
            "expression_semantics",
            "native_data_and_assets",
            "h90_routing_and_assignments",
            "h90_manual_pairing",
        ]);
        if !unresolved.is_empty() {
            gaps.push("unresolved_parameters");
        }
        if !unknown_assignments.is_empty() {
            gaps.push("bypass_assignment");
        }
        Ok(json!({
            "format":"rigzen.qc-patch", "version":1, "editable":false,
            "selected_scene":selected.map(|i|SCENES[i]),
            "qc":{
                "name":self.name,"firmware":self.firmware,
                "scene_labels":self.scenes,"default_scene":self.default_scene,
                "scene_colors":self.performance.colors,"stomps":self.performance.stomps,
                "global":self.performance.global,"model_metadata":self.performance.blocks,
                "models":self.models,"model_names":self.model_names,"routes":self.routes,"midi":self.midi,"controls":controls
            },
            "coverage":{
                "schema_1":self.coverage(None),
                "catalog":self.catalog_evidence(),
                "schema_1_omissions":omitted,
                "unresolved":unresolved,
                "unknown_bypass_assignment":unknown_assignments,
                "gaps":gaps
            },
            "dependencies":{"mic_selectors":dependencies,"qc_on_load_table":"midi_messages","h90_manual_pairing":null}
        }))
    }
}

impl Rig {
    /// Export observations without serial numbers, file paths, capture IDs,
    /// opaque string controls, or a claim that this patch can be installed.
    pub fn qc_patch(&self, scene: Option<char>) -> Result<Value> {
        self.qc
            .as_ref()
            .context("a QC patch requires a QC input")?
            .patch(scene)
    }
}
