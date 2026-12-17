//! Read-only catalog observations for fields that have no verified edit
//! conversion. Counts describe the named controls only. An additional value
//! outside that range has no established purpose, even when it is zero.
use super::Snapshot;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

use super::models::{self, Domain};
pub(super) fn count(model: u32) -> Option<usize> {
    Some(models::fields(model)?.len())
}

// Protected native fields may have display metadata without a conversion.
pub(super) fn scale(model: u32, index: usize) -> Option<Value> {
    match &models::control(model, index)?.domain {
        Domain::Native {
            unverified_display, ..
        } => unverified_display.clone(),
        _ => None,
    }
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
