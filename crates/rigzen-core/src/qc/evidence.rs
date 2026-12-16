//! Read-only catalog observations for fields that have no verified edit
//! conversion. Counts describe the named controls only. An additional value
//! outside that range has no established purpose, even when it is zero.
use super::Snapshot;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn count(model: u32) -> Option<usize> {
    Some(match model {
        10002 => 2,
        10 | 45 | 16005 | 18001 => 3,
        46 | 13008 | 23000 | 28000 => 4,
        1181 | 4003 | 5011 => 5,
        8 | 5005 | 10004 | 11000 => 7,
        7024 => 8,
        1183 | 8012 => 9,
        24003 => 10,
        1028 => 11,
        4005 => 13,
        1139 => 15,
        12025 | 12033 | 12036 => 21,
        6012 => 25,
        12079 | 12081 | 32078 => 31,
        _ => return None,
    })
}

// These values describe a display. They do not define a reversible
// transformation. Leave missing ranges and symbolic skews explicit.
pub(super) fn scale(model: u32, index: usize) -> Option<Value> {
    Some(match (model, index) {
        (18001, 1) => {
            json!({"min":-24,"max":24,"unit":"semitones","steps":49,"integer_display":true,"skew":1.0})
        }
        (18001, 2) => {
            json!({"min":-100,"max":100,"unit":"cents","steps":201,"integer_display":true,"skew":1.0})
        }
        (24003, 5) => json!({"min":100,"max":10000,"unit":"Hz","steps":250,"skew":"LOG_SKEW"}),
        (24003, 7) => json!({"min":1,"max":10,"unit":"","steps":100,"skew":"LOG_SKEW"}),
        (12025 | 12033 | 12036 | 12079 | 12081 | 32078, 2 | 10) => {
            json!({"min":"MIN_CABSIM_DB","max":"MAX_CABSIM_DB","unit":"dB","skew":4.9594844})
        }
        (13008, 0) => {
            json!({"min":"MIN_FXLOOP_OUT_GAIN_DB","max":"MAX_FXLOOP_OUT_GAIN_DB","unit":"dB","min_label":"OFF"})
        }
        (13008, 1) => {
            json!({"min":"MIN_FXLOOP_IN_GAIN_DB","max":"MAX_FXLOOP_IN_GAIN_DB","unit":"dB","min_label":"OFF"})
        }
        (10004, 3 | 4) => {
            json!({"min":"MIN_MIXER_DB","max":"MAX_MIXER_DB","unit":"dB","min_label":"OFF"})
        }
        (10004, 5) => {
            json!({"min":"MIN_EQ_FREQ","max":"MAX_EQ_FREQ","unit":"Hz","steps":200,"skew":0.17722914651016206})
        }
        _ => return None,
    })
}

impl Snapshot {
    pub(super) fn catalog_evidence(&self) -> Value {
        let mut observed = BTreeMap::<&str, BTreeSet<usize>>::new();
        let mut scales = BTreeMap::new();
        let mut outside = vec![];
        for (address, _, _) in self.controls() {
            let Some((owner, suffix)) = address.rsplit_once(".param[") else {
                continue;
            };
            let Some(i) = suffix
                .strip_suffix(']')
                .and_then(|v| v.parse::<usize>().ok())
            else {
                continue;
            };
            observed.entry(owner).or_default().insert(i);
            if let Some(&model) = self.models.get(owner) {
                if let Some(v) = scale(model, i) {
                    scales.insert(address, v);
                }
                if count(model).is_some_and(|n| i >= n) {
                    outside.push(address);
                }
            }
        }
        let mut missing = vec![];
        let mut unknown = BTreeMap::new();
        for (owner, &model) in &self.models {
            if let Some(n) = count(model) {
                for i in 0..n {
                    if !observed
                        .get(owner.as_str())
                        .is_some_and(|set| set.contains(&i))
                    {
                        missing.push(format!("{owner}.param[{i}]"));
                    }
                }
            } else {
                unknown.insert(owner, model);
            }
        }
        outside.sort_unstable();
        json!({"outside_catalog":outside,"missing_parameters":missing,"unknown_models":unknown,
            "unverified_scales":scales})
    }
}
