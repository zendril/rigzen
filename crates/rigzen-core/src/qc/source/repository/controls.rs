//! Check the meaning of the controls used by the 4.1.0 source compiler.
//! A stable catalog and matching labels alone cannot identify a scale.
//! The number of UI steps never grants permission to round a raw value.
use super::{Definition, Model, Parameter, Repository, States};
use crate::qc::{
    catalog,
    observations::{Observation, read_only},
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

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
    Some(match (model, index) {
        (4003, 4) | (4005, 1..=9 | 12) => 241,
        (4005, 0) => 482,
        (4005, 10) => 19002,
        (5005, 0) => 721,
        (5005, 1) => 190,
        (5005, 2) | (8012, 2..=4) | (16005, 0) | (24003, 4) => 500,
        (5005, 3) => 600,
        (5005, 4) | (28000, 3) => 481,
        (5005, 5)
        | (5011, 4)
        | (6012, 0 | 3 | 4 | 8 | 9)
        | (8012, 0 | 1 | 5..=7)
        | (18001 | 28000, 0)
        | (24003, 9) => 1001,
        (6012, 5 | 13 | 22) => 101,
        (6012, 10 | 11) => 200,
        (6012, 12) => 90,
        (6012, 16) => 401,
        (6012, 18) => 551,
        (6012, 19 | 20) | (24003, 3 | 6 | 8) => 201,
        (6012, 21) => 121,
        (12025 | 12033 | 12036 | 12079 | 12081 | 32078, 18) | (32078, 3 | 11) | (24003, 0) => 360,
        (24003, 1 | 2) => 1000,
        _ => return None,
    })
}

fn switch_condition(model: u32, i: usize) -> Option<(&'static str, usize, Option<usize>)> {
    Some(match (model, i) {
        (10004, 2) => ("toggleOn", 0, Some(0)),
        (10004, 3 | 4) => ("toggleOn", 0, Some(1)),
        (10004, 5 | 6) => ("toggleOn", 0, Some(2)),
        (7024, 1) => ("toggleOff", 2, None),
        (7024, 3) => ("toggleOn", 2, None),
        (6012, 2) => ("toggleOn", 1, None),
        (6012, 3) => ("toggleOff", 1, None),
        (6012, 7) => ("toggleOn", 6, None),
        (6012, 8) => ("toggleOff", 6, None),
        _ => return None,
    })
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
            Some("LIN_SKEW") | None => wanted == 1.,
            _ => self.equal("skew", wanted),
        }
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
        let base = if (model, i) == (7024, 3) { 7 } else { 0 };
        let end = base + choices.len() - 1;
        let default = self.default.as_deref()?.parse::<f64>().ok()?;
        if !(self.equal("min", base as f64)
            && self.equal("max", end as f64)
            && self.count(Some(choices.len() as u32))
            && self.skew(1.)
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
        let model = m.id;
        if !self.condition_matches(model, i) {
            return Some("control_condition");
        }
        if let Some(r) = catalog::range(model, i) {
            let mixer = matches!((model, i), (11000, 0 | 2 | 5) | (23000, 0));
            let bounds = if mixer {
                self.field("min") == Some("MIN_MIXER_DB")
                    && self.field("max") == Some("MAX_MIXER_DB")
            } else {
                self.equal("min", r.min) && self.equal("max", r.max)
            };
            if !(bounds && self.skew(r.skew) && self.field("units") == Some(unit(r.unit))) {
                return Some("display_scale");
            }
            if !self.count(steps(model, i)) {
                return Some("display_steps");
            }
        } else {
            match read_only(model, i) {
                Some(Observation::Selector(_, labels)) => {
                    if self.ordinal(model, i, labels).is_none() {
                        return Some("selector_layout");
                    }
                }
                Some(Observation::Switch(_)) => {
                    let labels = match self.field("stepNames") {
                        Some(names) if (model, i) == (16005, 2) => names == "Normal,Inverted",
                        Some(names) => names.eq_ignore_ascii_case("off,on"),
                        None => (model, i) != (16005, 2),
                    };
                    if !(self.equal("min", 0.)
                        && self.equal("max", 1.)
                        && self.count(Some(2))
                        && self.skew(1.)
                        && labels)
                    {
                        return Some("switch_layout");
                    }
                }
                _ => {}
            }
        }
        None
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
                if let Some(reason)=p.control_issue(m,i){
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
                    (value!="LIN_SKEW" && !value.parse::<f64>().is_ok_and(f64::is_finite)).then_some((k,value))
                }).collect::<BTreeMap<_,_>>();
                if !unresolved.is_empty(){
                    symbols.insert(key.clone(),json!({"tokens":unresolved,
                        "conversion":if catalog::range(m.id,i).is_some(){"pinned_profile"}else{"protected_native"}}));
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
