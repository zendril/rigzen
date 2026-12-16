//! Offline coverage for a selected native program. Never combine a saved
//! assignment table with an unrelated working snapshot.
use super::{Program, assignments::performance, effects};
use crate::{Rig, recipe};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

impl Program {
    pub(crate) fn patch(&self) -> Value {
        let mut controls = BTreeMap::new();
        let mut extra_fields = Vec::new();
        let mut layouts = BTreeMap::new();
        let mut availability = BTreeSet::new();
        let mut unsupported = BTreeSet::new();
        let mut perf = performance(self);
        let fields = recipe::effects(self).ok().map(|(_, fields)| fields);
        let can_draft = fields.as_ref().is_some_and(|fields| {
            fields.iter().all(|((s, k), f)| {
                self.algorithm_data[s]
                    .get(*k)
                    .and_then(Value::as_f64)
                    .is_some_and(|x| effects::valid(f, x))
            })
        });
        if let Some(fields) = fields {
            for ((s, k), spec) in fields {
                let key = format!("{s}.{k}");
                let value = self.algorithm_data[&s].get(k).and_then(Value::as_f64);
                let valid = value.is_some_and(|v| effects::valid(spec, v));
                let editable = can_draft && valid;
                if editable {
                    availability.insert(key.clone());
                }
                if !valid {
                    unsupported.insert(key.clone());
                }
                controls.insert(key,json!({"name":spec.name,"unit":spec.unit,"value":value,
                    "editable":editable,"status":if editable {"editable"} else if valid {"observed"} else {"unresolved"}}));
            }
        }
        for (&side, alg) in &self.algorithm_data {
            let text = |k: &str| {
                alg.get(k)
                    .and_then(Value::as_str)
                    .filter(|s| s.len() <= 128)
            };
            layouts.insert(
                side,
                json!({"algorithm":text("algorithm_name"),"version":text("version")}),
            );
            for k in alg.keys() {
                if matches!(
                    k.as_str(),
                    "preset_name" | "algorithm_name" | "product_id" | "version"
                ) {
                    continue;
                }
                let key = format!("{side}.{k}");
                if !controls.contains_key(&key) {
                    extra_fields.push(key);
                }
            }
        }
        let mut unresolved = perf["unresolved"]
            .take()
            .as_array()
            .cloned()
            .unwrap_or_default();
        if !can_draft {
            unresolved.push(json!("unsupported_layout_or_control_set"));
        }
        unresolved.extend(unsupported.into_iter().map(Value::String));
        let assignments = perf["assignments"].take();
        let tables = perf["assignment_tables"].take();
        let routing = perf["routing"].take();
        let observed = assignments
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, v)| v["status"] == "observed")
            .count();
        json!({
            "format":"rigzen.h90-patch","version":1,"editable":false,
            "h90":{"name":self.name,"preset_labels":self.preset_labels,
                "algorithms":layouts,"controls":controls,"routing":routing,"general":perf["general"],
                "assignments":assignments,"assignment_tables":tables},
            "coverage":{"complete_program":false,
                "schema_1":{"available_rows":availability.len(),"editable_controls":availability},
                "schema_1_extra_fields":extra_fields,
                "observed_assignments":observed,"editable_assignments":0,
                "unresolved":unresolved,
                "gaps":["unmodeled_native_fields","assignment_edits","device_midi_configuration","working_state"]}
        })
    }

    pub(crate) fn scope(&self, selected: Option<usize>) -> Value {
        let patch = self.patch();
        json!({"complete_program":false,
            "available_rows":patch["coverage"]["schema_1"]["available_rows"],
            "selected_rows":selected,"routing":patch["h90"]["routing"],
            "observed_assignments":patch["coverage"]["observed_assignments"],
            "editable_assignments":0,"unresolved":patch["coverage"]["unresolved"]})
    }
}

impl Rig {
    pub fn h90_patch(&self) -> Result<Value> {
        let saved = self.sysex.as_ref().and_then(|s| s.saved.as_ref());
        ensure!(
            self.h90.is_none() || saved.is_none(),
            "provide only one saved H90 program"
        );
        let program = self
            .h90
            .as_ref()
            .or(saved)
            .context("an H90 patch requires a selected program or saved reply")?;
        ensure!(
            !program.algorithm_data.is_empty(),
            "no H90 algorithm payloads"
        );
        Ok(program.patch())
    }
}
