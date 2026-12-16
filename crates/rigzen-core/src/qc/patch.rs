//! Read-only observations, deliberately separate from the editable recipe.
//! Only name a discrete state if every entry has the proven native type.
use super::{SCENES, Snapshot, index};
use crate::Rig;
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) struct Description {
    pub kind: &'static str,
    pub name: Option<&'static str>,
    pub recipe_covered: bool,
    model: Option<u32>,
}

impl Description {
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

impl Snapshot {
    pub(super) fn describe(&self, address: &str, values: &[Value], scene: bool) -> Description {
        let (owner, field) = address.rsplit_once('.').unwrap_or((address, ""));
        let model = self.models.get(owner).copied();
        let uniform = scene || values.windows(2).all(|p| p[0] == p[1]);
        let (kind, name) = if field == "bypass" && values.iter().all(Value::is_boolean) {
            ("bypass", Some("BYPASS"))
        } else if matches!(model, Some(1181 | 1183))
            && field == "param[1]"
            && matches!(values.len(), 1 | 8)
            && uniform
            && values.iter().all(|v| switch(v).is_some())
        {
            ("switch", Some("BRIGHT"))
        } else if let Some(p) = self
            .parameters
            .get(address)
            .filter(|p| uniform && !values.is_empty() && p.display.iter().all(Option::is_some))
        {
            ("continuous", Some(p.range.name))
        } else {
            ("unresolved", None)
        };
        Description {
            kind,
            name,
            model,
            recipe_covered: kind == "continuous",
        }
    }

    fn patch(&self, selected: Option<char>) -> Result<Value> {
        let selected = selected.map(|c| index(&c.to_string())).transpose()?;
        let mut controls = BTreeMap::new();
        let mut omitted = Vec::new();
        let mut unresolved = Vec::new();
        let mut unknown_assignments = Vec::new();
        for (addr, values, scene) in self
            .scene_controls
            .iter()
            .map(|(k, v)| (k, &v[..], true))
            .chain(self.static_controls.iter().map(|(k, v)| (k, &v[..], false)))
        {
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
                "unit":p.map(|p|p.range.unit)
            });
            // Scene tables for bypass are observations even when assignment
            // is unknown. Never infer a switch from an arbitrary 0 or 1.
            let value = |i: usize| -> Value {
                if let Some(state) = info.state(&values[i]) {
                    json!(state)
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
                entry["values"] = json!(states);
            } else if !values.is_empty() {
                entry["shared"] = value(0);
            }
            controls.insert(addr, entry);
        }

        Ok(json!({
            "format":"rigzen.qc-patch", "version":1, "editable":false,
            "selected_scene":selected.map(|i|SCENES[i]),
            "qc":{
                "name":self.name,"firmware":self.firmware,
                "scene_labels":self.scenes,"default_scene":self.default_scene,
                "models":self.models,"routes":self.routes,"midi":self.midi,"controls":controls
            },
            "coverage":{
                "schema_1_omissions":omitted,
                "unresolved":unresolved,
                "unknown_bypass_assignment":unknown_assignments,
                "gaps":["full_topology","scene_colors","expression_and_stomp_assignments",
                    "native_data_and_assets","h90_routing_and_assignments","h90_manual_pairing"]
            },
            "dependencies":{"qc_on_load_table":"midi_messages","h90_manual_pairing":null}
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
