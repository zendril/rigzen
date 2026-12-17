//! Read-only view of inherited target declarations. A returned scale or
//! default is evidence for review, never a new normalization or live grant.
use super::*;
use crate::qc::models::{self, Domain};

impl Parameter {
    fn declaration(&self, id: u32, i: usize) -> Value {
        let known = models::control(id, i);
        let mismatch = known.and_then(|c| {
            let kind = match c.domain {
                Domain::Continuous { .. } => matches!(
                    self.kind.as_str(),
                    "float" | "fader" | "int" | "floatWithLed"
                ),
                Domain::Switch { .. } => matches!(self.kind.as_str(), "switch" | "toggleButton"),
                Domain::Mic => self.kind == "string",
                Domain::Selector { .. } => {
                    matches!(self.kind.as_str(), "comboBox" | "rotarySwitch" | "switch")
                }
                Domain::Native {
                    empty_string: true, ..
                } => self.kind == "string",
                Domain::Native { .. } => matches!(
                    self.kind.as_str(),
                    "float"
                        | "switch"
                        | "comboBox"
                        | "rotarySwitch"
                        | "int"
                        | "fader"
                        | "floatWithLed"
                        | "toggleButton"
                        | "empty"
                        | "meter"
                        | "grMeter"
                ),
            };
            if !kind || !self.label(id, i, c.name) {
                Some("label_or_type")
            } else {
                self.descriptor_issue(id, i)
            }
        });
        let unresolved = ["min", "max", "skew"]
            .into_iter()
            .filter_map(|k| {
                let v = self.fields.get(k)?;
                (v != "LIN_SKEW" && !v.parse::<f64>().is_ok_and(f64::is_finite)).then_some((k, v))
            })
            .collect::<BTreeMap<_, _>>();
        let status = match known {
            None => "unreviewed",
            Some(_) if mismatch.is_some() => "conflict",
            Some(c) if matches!(c.domain, Domain::Native { .. }) => "protected",
            _ => "reviewed",
        };
        json!({"index":i,"label":self.name,"type":self.kind,"default":self.default,
            "declaration":self.fields,"symbolic_tokens":unresolved,"status":status,"conflict":mismatch})
    }
}

impl Repository {
    /// Preflight standalone tones with the same per-model checks as an
    /// authorized installation, even if hardware will never be opened.
    pub(crate) fn tone_dependencies(&self, models: &BTreeSet<u32>) -> Result<Vec<u32>> {
        let mut dependencies = vec![];
        for key in models {
            let view = self.discover(Some(*key))?;
            let model = &view["models"][0];
            ensure!(
                model["id"] == *key && model["status"] == "checked_declarations",
                "QC catalog lacks the reviewed model or control declarations for {key}"
            );
            if model["has_plugin_dependency"] == true {
                dependencies.push(*key);
            }
        }
        Ok(dependencies)
    }

    pub(crate) fn discover(&self, query: Option<u32>) -> Result<Value> {
        let index = self
            .index
            .as_ref()
            .context("unrecognized QC target model catalog")?;
        let mut out = vec![];
        for (&id, m) in &index.models {
            if query.is_some_and(|q| q != id) {
                continue;
            }
            let mut parents = vec![];
            let layout = index.layout(id, &mut parents);
            let registered = models::model(id);
            let mut row = json!({"id":id,"name":m.name,"registered":registered.is_some(),
                "has_plugin_dependency":parents.iter().chain([&id]).any(|k|index.models.get(k).is_some_and(|p|p.plugin.is_some())),
                "parameter_count":layout.as_ref().ok().map(|l|l.len()),"inherits":parents});
            let status = match layout {
                Err(_) => "unresolved_inheritance",
                Ok(fields) => {
                    let matching = registered.is_some_and(|known| {
                        known.name == m.name
                            && models::fields(id).is_some_and(|c| fields.len() == c.len())
                    });
                    let mut conflict = false;
                    if query.is_some() {
                        let items = fields
                            .iter()
                            .enumerate()
                            .map(|(i, p)| p.declaration(id, i))
                            .collect::<Vec<_>>();
                        conflict = items.iter().any(|p| p["status"] == "conflict");
                        row["controls"] = Value::Array(items);
                    }
                    if registered.is_none() {
                        "unreviewed"
                    } else if !matching || conflict {
                        "conflict"
                    } else if query.is_some() {
                        "checked_declarations"
                    } else {
                        "name_and_count_only"
                    }
                }
            };
            row["status"] = status.into();
            out.push(row);
        }
        Ok(
            json!({"recognized":true,"available":index.models.len(),"listed":out.len(),"models":out,
            "license_confirmed":false,"observed_factory_values":false,"grants_write_access":false}),
        )
    }
}
