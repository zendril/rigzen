//! Effective controls in this program, including assignments for each
//! algorithm. A supported offline route can lack a creation encoder.
use super::*;
use crate::h90::{install, models::BOOK};

impl Definition {
    pub(crate) fn capabilities(&self, compact: bool) -> Result<Value> {
        let codes =
            [&self.a, &self.b].map(|s| s.algorithm.as_ref().map_or(BOOK.thru.code, |a| a.code));
        let layout = BOOK
            .layout(codes)
            .context("H90 program outside the reviewed layout")?;
        let can_create = install::creation_supported(self);
        let permissions = self.performance_controls();
        let mut sides = BTreeMap::new();
        let mut assignments = 0;
        let mut domains = BTreeMap::new();
        let mut variations = BTreeMap::<String, Vec<Value>>::new();
        let mut controls = 0;
        for (letter, unit) in [('A', &self.a), ('B', &self.b)] {
            let Some(effect) = &unit.algorithm else {
                sides.insert(
                    letter,
                    json!({"algorithm":BOOK.thru.name,"control_count":0,
                    "preserved_properties":unit.properties.len(),"assignments":[]}),
                );
                continue;
            };
            let model = BOOK
                .code(effect.code)
                .context("unrecognized H90 algorithm")?;
            for (key, more) in effect.extensions(letter) {
                variations.insert(key, more.forms());
            }
            if let Some(rule) = effect.mix(letter) {
                let key = format!("{letter}.{}.midi_cc", rule.key);
                if permissions.contains_key(&key) {
                    let mut fields = json!({"cc":{"choices":rule.editable_cc}});
                    if model.edit_endpoints {
                        for name in ["start", "end"] {
                            fields[name] = json!({"min":0,"max":1});
                        }
                    }
                    domains.insert(key, fields);
                }
            }
            let mapped = effect
                .assignments
                .iter()
                .map(|assignment| {
                    let key = format!("{letter}.{}.{}", assignment.control, assignment.kind);
                    let editable = permissions
                        .get(&key)
                        .and_then(Value::as_object)
                        .map(|m| m.keys().cloned().collect::<Vec<_>>())
                        .unwrap_or_default();
                    if !editable.is_empty() && assignment.kind != "midi_cc" {
                        let fields = editable
                            .iter()
                            .map(|k| (k.clone(), json!({"min":0,"max":1})))
                            .collect::<serde_json::Map<_, _>>();
                        domains.insert(key.clone(), Value::Object(fields));
                    }
                    let target = if assignment.kind == "hot_switch" {
                        assignment.hot_switch
                    } else if assignment.kind == "midi_cc" {
                        assignment.cc
                    } else {
                        assignment.source_code
                    };
                    json!({"address":key,"control":assignment.control,"kind":assignment.kind,
                    "knob":assignment.knob,"selector":target,"reconstructed":true,
                    "source_edit_fields":editable,"included_in_supported_import":can_create})
                })
                .collect::<Vec<_>>();
            controls += model.controls.len();
            assignments += mapped.len();
            let mut side = json!({"algorithm":model.name,"version":model.version,"code":model.code,
                "assignments":mapped,"control_count":model.controls.len(),
                "preserved_properties":unit.properties.len(),"preserved_auxiliary":effect.auxiliary.len()});
            if !compact {
                side["controls"]=Value::Array(model.controls.iter().map(|field|json!({
                    "key":author::label(field),"address":format!("{letter}.{}",field.key),
                    "source_edit":true,"unit":field.unit,"minimum":field.min,"maximum":field.max,
                    "integer":field.integer,"choices":field.choices,"included_in_supported_import":can_create
                })).collect());
            }
            sides.insert(letter, side);
        }
        for (key, domain) in &domains {
            variations
                .entry(key.clone())
                .or_default()
                .insert(0, domain.clone());
        }
        let route = self.routing.as_str();
        let optional = permissions
            .iter()
            .filter_map(|(k, v)| v.is_null().then_some(k))
            .collect::<Vec<_>>();
        Ok(
            json!({"name":self.name,"sides":sides,"control_count":controls,
            "assignment_count":assignments,"optional_assignment_proposals":optional,
            "assignment_edit_domains":domains,"variation_assignment_forms":variations,
            "program_properties":self.program.len(),"controller_targets":self.targets.iter().map(BTreeMap::len).sum::<usize>(),
            "routing":route,"source_routing_edit":permissions.contains_key("routing"),
            "supported_creation_routes":layout.create,"creation_encoder":can_create,
            "creation_blockers":if can_create{Vec::new()}else{vec!["unsupported_h90_creation_layout_or_routing"]},
            "windows_working_readback_for_layout":layout.working_readback.contains(&route),
            "windows_creation_readback_for_layout":layout.creation_readback.contains(&route)}),
        )
    }
}
