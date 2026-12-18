//! Check the meaning of the controls used by the 4.1.0 source compiler.
//! A stable catalog and matching labels alone cannot identify a scale.
//! The number of UI steps never grants permission to round a raw value.
use super::{Definition, Model, Parameter, Repository, States};
use crate::qc::{
    catalog,
    models::{self, Domain},
    observations::{Observation, read_only},
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

mod compatibility;
#[cfg(test)]
mod tests;

pub(super) fn unit(unit: &str) -> &str {
    match unit {
        "knob" | "position" | "ratio" | "bipolar" | "pan" | "balance" => "",
        _ => unit,
    }
}

// Number of declared display positions, when present. Do not derive a
// snapping rule from this count or infer it from the display precision.
pub(super) fn steps(model: u32, index: usize) -> Option<u32> {
    if let Domain::Continuous { steps, .. } = models::control(model, index)?.domain {
        steps
    } else {
        None
    }
}

fn switch_condition(model: u32, i: usize) -> Option<(&'static str, usize, Option<usize>)> {
    let condition = models::control(model, i)?.condition.as_ref()?;
    Some((condition.key, condition.control, condition.step))
}

fn condition_evidence(model: &Model, i: usize) -> Option<Value> {
    let (key, source, step) = switch_condition(model.id, i)?;
    let trigger = model.parameters.get(source)?;
    let expected = match (read_only(model.id, source)?, step) {
        (Observation::Switch(_), None) => json!(key == "toggleOn"),
        (Observation::Selector(_, choices), Some(step)) => json!(choices.get(step)?),
        _ => return None,
    };
    let matches = match &trigger.values {
        States::Shared(v) => json!({"shared":*v==expected}),
        States::Scenes(v) => {
            json!({"scenes":v.iter().map(|(scene,v)|(*scene,*v==expected)).collect::<BTreeMap<_,_>>()})
        }
    };
    Some(json!({"condition":key,"control":source,"equals":expected,"source_matches":matches}))
}

impl Parameter {
    fn field(&self, key: &str) -> Option<&str> {
        self.fields.get(key).map(String::as_str)
    }
    fn equal(&self, key: &str, wanted: f64) -> bool {
        self.field(key).and_then(|s| s.parse::<f64>().ok()) == Some(wanted)
    }
    fn skew(&self, wanted: f64) -> bool {
        match self.field("skew") {
            // The reviewed profile also permits omission for a linear control.
            Some("LIN_SKEW") | None => {
                catalog::constant(models::BOOK.firmware, "LIN_SKEW") == Some(wanted)
            }
            _ => self.equal("skew", wanted),
        }
    }
    fn scale_issue(
        &self,
        range: catalog::Range,
        bounds: Option<[&str; 2]>,
        count: Option<u32>,
    ) -> Option<&'static str> {
        // Tables in a catalog can inform a draft. Matching endpoints and a
        // UI count cannot verify a native table or numeric increment.
        if range.linear_points.is_some() {
            return Some("unverified_point_table");
        }
        if range.step_size.is_some() {
            return Some("unverified_step_size");
        }
        let bound = |key, expected, symbol| match symbol {
            Some(token) => {
                self.field(key) == Some(token)
                    && catalog::constant(models::BOOK.firmware, token) == Some(expected)
            }
            None => self.equal(key, expected),
        };
        if !bound("min", range.min, bounds.map(|b| b[0]))
            || !bound("max", range.max, bounds.map(|b| b[1]))
            || !self.skew(range.skew)
            || self.field("units") != Some(unit(range.unit))
        {
            return Some("display_scale");
        }
        if !self.count(count) {
            return Some("display_steps");
        }
        // A list of named choices is not a continuous range, even when its
        // first and last positions happen to match the registered endpoints.
        if self.field("stepNames").is_some_and(|s| !s.is_empty()) {
            return Some("display_choices");
        }
        None
    }
    fn count(&self, expected: Option<u32>) -> bool {
        match (expected, self.field("steps")) {
            (None, None) => true,
            (Some(n), Some(k)) => k == n.to_string(),
            _ => false,
        }
    }
    fn condition_matches(&self, model: u32, i: usize) -> bool {
        let expected = switch_condition(model, i);
        for key in ["toggleOn", "toggleOff", "toggleStep"] {
            let wanted = expected.and_then(|(k, index, step)| {
                if key == k {
                    Some(index)
                } else if key == "toggleStep" {
                    step
                } else {
                    None
                }
            });
            if self.field(key) != wanted.map(|v| v.to_string()).as_deref() {
                return false;
            }
        }
        true
    }
    fn ordinal(&self, model: u32, i: usize, choices: &[&str]) -> Option<usize> {
        let Domain::Selector { base, unit, .. } = models::control(model, i)?.domain else {
            return None;
        };
        let end = base + choices.len() - 1;
        let default = self.default.as_deref()?.parse::<f64>().ok()?;
        if !(self.equal("min", base as f64)
            && self.equal("max", end as f64)
            && self.count(Some(choices.len() as u32))
            && self.skew(1.)
            && self.field("units").unwrap_or_default() == unit.unwrap_or_default()
            && self
                .field("stepNames")?
                .split(',')
                .map(str::trim)
                .eq(choices.iter().copied())
            && default.fract() == 0.
            && (base as f64..=end as f64).contains(&default))
        {
            return None;
        }
        Some(default as usize - base)
    }

    pub(super) fn selector_change(&self, m: &Model, i: usize) -> bool {
        let Some(Observation::Selector(_, labels)) = read_only(m.id, i) else {
            return false;
        };
        self.ordinal(m.id, i, labels).is_some_and(
            |n| !matches!(&m.parameters[i].values, States::Shared(v) if v == labels[n]),
        )
    }

    pub(super) fn control_issue(&self, m: &Model, i: usize) -> Option<&'static str> {
        self.descriptor_issue(m.id, i)
    }
    pub(super) fn descriptor_issue(&self, model: u32, i: usize) -> Option<&'static str> {
        // A catalog may retain extra control metadata. Neither one axis nor
        // an unexplained pair establishes a reviewed display conversion.
        if self.field("xValues").is_some() || self.field("yValues").is_some() {
            return Some("unverified_point_table");
        }
        if !matches!(self.field("dynamic"), None | Some("0" | "false")) {
            return Some("dynamic_control");
        }
        if !self.condition_matches(model, i) {
            return Some("control_condition");
        }
        let control = models::control(model, i)?;
        match &control.domain {
            Domain::Continuous { catalog_bounds, .. } => {
                self.scale_issue(control.range()?, *catalog_bounds, steps(model, i))
            }
            Domain::Selector { choices, .. } => self
                .ordinal(model, i, choices)
                .is_none()
                .then_some("selector_layout"),
            Domain::Switch { labels, .. } => {
                let labels = match (*labels, self.field("stepNames")) {
                    (Some(pair), actual) => Some(pair) == actual,
                    (None, Some(names)) => names.eq_ignore_ascii_case("off,on"),
                    (None, None) => true,
                };
                let matches = self.equal("min", 0.)
                    && self.equal("max", 1.)
                    && self.count(Some(2))
                    && self.skew(1.)
                    && self.field("units").is_none_or(str::is_empty)
                    && labels;
                (!matches).then_some("switch_layout")
            }
            Domain::Native { .. } | Domain::Mic => None,
        }
    }

    /// Advisory only. Missing or unreadable control defaults must never be
    /// substituted for insertion readback. Selectors also need a known
    /// default ordinal for compatibility, as checked by descriptor_issue.
    fn declared_default(&self, model: u32, i: usize) -> Option<Value> {
        let text = self.default.as_deref()?;
        let control = models::control(model, i)?;
        match &control.domain {
            Domain::Continuous { catalog_bounds, .. } => {
                let range = control.range()?;
                let value = if catalog_bounds.is_some_and(|names| names.contains(&text)) {
                    catalog::constant(models::BOOK.firmware, text)?
                } else {
                    text.parse::<f64>().ok()?
                };
                range.accepts(value, range.unit).then(|| json!(value))
            }
            Domain::Selector { choices, .. } => {
                Some(json!(choices[self.ordinal(model, i, choices)?]))
            }
            Domain::Switch { .. } => match text.parse::<f64>().ok()? {
                0. => Some(json!(false)),
                1. => Some(json!(true)),
                _ => None,
            },
            Domain::Native { .. } | Domain::Mic => None,
        }
    }
}

impl Repository {
    pub(crate) fn control_review(&self, d: &Definition) -> Option<Value> {
        let catalog = self.index.as_ref()?;
        let mut symbols = BTreeMap::new();
        let mut selectors = BTreeMap::new();
        let mut conditions = BTreeMap::new();
        let mut counts = BTreeMap::new();
        let mut issues = BTreeMap::new();
        let mut compared = 0;
        d.visit_layout(|at,m,_|{
            let Ok(layout)=catalog.layout(m.id,&mut vec![]) else {return;};
            if layout.len()+1!=m.parameters.len(){return;}
            for (i,p) in layout.into_iter().enumerate(){
                let key=format!("{at}.param[{i}]");
                let field=&m.parameters[i];
                if !p.matches(m,i){continue;}
                let issue = p.control_issue(m,i);
                if let Some(reason)=issue {
                    issues.insert(key.clone(),reason);
                } else if catalog::range(m.id,i).is_some() || matches!(field.unit.as_str(),"switch"|"selector"){
                    compared+=1;
                }
                if p.selector_change(m, i) {
                    issues.entry(key.clone()).or_insert("selector_requires_nondefault_value");
                }
                if let Some(info)=condition_evidence(m,i) {
                    conditions.insert(key.clone(),info);
                }
                if let Some(n)=p.field("steps").and_then(|k|k.parse::<u32>().ok()) {
                    counts.insert(key.clone(),n);
                }
                let unresolved=["min","max","skew"].into_iter().filter_map(|k|{
                    let value=p.field(k)?;
                    ((k!="skew" || value!="LIN_SKEW") && !value.parse::<f64>().is_ok_and(f64::is_finite)).then_some((k,value))
                }).collect::<BTreeMap<_,_>>();
                if !unresolved.is_empty(){
                    symbols.insert(key.clone(),json!({"tokens":unresolved,
                        "conversion":if issue.is_some(){"conflict"}else if catalog::range(m.id,i).is_some(){"pinned_profile"}else{"protected_native"}}));
                }
                if let Some(Observation::Selector(_,options))=read_only(m.id,i){
                    let default=p.ordinal(m.id,i,options).map(|n|options[n]);
                    selectors.insert(key,json!({"catalog_default":default,
                        "shared_value_matches":matches!(&field.values,States::Shared(Value::String(s)) if Some(s.as_str())==default)}));
                }
            }
        });
        Some(
            json!({"reviewed_control_positions":compared,"issues":issues,"selectors":selectors,
            "symbols":symbols,"conditional_controls":conditions,"declared_step_counts":counts,
            "device_rounding_verified":false,"dynamic_audio_behavior_verified":false}),
        )
    }
}
