//! Read-only dependency evidence for offline QC installation reviews.
//! A catalog entry is neither proof of entitlement nor a successful insertion.
use super::{Definition, Model, States};
use crate::digest;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

mod catalog;
pub use catalog::Catalog;
pub(in crate::qc) use catalog::SessionControls;
pub(crate) use catalog::{Measurement, Trial};
mod controls;
mod discover;
mod envelope;
mod impact;
#[cfg(test)]
pub(crate) mod tests;

#[derive(serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Parameter {
    replace: Option<String>,
    name: String,
    kind: String,
    default: Option<String>,
    fields: BTreeMap<String, String>,
}
#[derive(serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Entry {
    category: u32,
    metadata: BTreeMap<String, String>,
    name: String,
    parent: Option<u32>,
    plugin: Option<u32>,
    sku: Option<u32>,
    params: Vec<Parameter>,
}

#[derive(serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Category {
    name: Option<String>,
    hidden: Option<String>,
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Index {
    categories: BTreeMap<u32, Category>,
    models: BTreeMap<u32, Entry>,
    #[serde(skip)]
    tokens: BTreeMap<u32, String>,
    #[serde(skip)]
    model_encodings: BTreeMap<u32, String>,
    #[serde(skip)]
    count: usize,
    #[serde(skip)]
    payload: String,
    #[serde(skip)]
    definitions: String,
}

pub(crate) struct Repository {
    raw: String,
    gzip: bool,
    index: Option<Index>,
}

pub(crate) struct Comparison {
    pub compatible: bool,
    pub bytes_match: bool,
    pub report: Value,
}

impl Repository {
    pub(crate) fn read(bytes: &[u8]) -> Self {
        Self {
            raw: digest(bytes),
            gzip: bytes.starts_with(&[31, 139]),
            index: Index::parse(bytes).ok(),
        }
    }

    pub(crate) fn compare(&self, other: &Self) -> Comparison {
        let bytes_match = self.raw == other.raw;
        let mut report = json!({"before_sha256":self.raw,"check_sha256":other.raw,
            "byte_identical":bytes_match,"opaque_semantics_verified":false,
            "entitlements_verified":false,"assets_verified":false,"device_write_allowed":false});
        let (compatible, scope) = match (&self.index, &other.index) {
            (Some(a), Some(b)) => {
                let same = a.definitions == b.definitions;
                let changed = a
                    .tokens
                    .iter()
                    .filter(|(id, v)| b.tokens.get(id) != Some(v))
                    .count();
                report["model_count"] = a.models.len().into();
                report["parameter_count"] = a.count.into();
                report["model_definitions_match"] = same.into();
                report["nonempty_blob_count"] = a.tokens.len().into();
                report["changed_blob_count"] = changed.into();
                report["uncompressed_bytes_match"] = (a.payload == b.payload).into();
                // A single changed token is not the per-session pattern. For
                // the latter every nonempty token must rotate at fixed width.
                if a.payload == b.payload {
                    (
                        true,
                        if bytes_match {
                            "identical"
                        } else {
                            "compression_only"
                        },
                    )
                } else if same && changed >= 2 && changed == a.tokens.len() {
                    (true, "all_model_blobs_changed")
                } else if same {
                    (false, "unexplained_blob_change")
                } else {
                    (false, "definitions_or_envelope_changed")
                }
            }
            (None, None) if !self.gzip && !other.gzip => {
                // Legacy opaque observations have only exact-byte evidence.
                (bytes_match, "opaque_bytes_only")
            }
            _ => (false, "unrecognized_or_invalid_catalog"),
        };
        report["comparison"] = scope.into();
        report["compatible_for_offline_review"] = compatible.into();
        Comparison {
            compatible,
            bytes_match,
            report,
        }
    }

    /// Version 1 journal hashes include a specific projection of the
    /// descriptive plugin list. All inherited controls are still checked.
    /// Readiness and catalog queries list root dependencies as well.
    pub(crate) fn plan_requirements(&self, source: &Definition) -> Option<(bool, Value)> {
        self.index.as_ref().map(|i| i.review_fields(source, true))
    }
    pub(crate) fn requirements(&self, source: &Definition) -> Option<(bool, Value)> {
        self.index.as_ref().map(|i| i.review(source))
    }
}

impl Index {
    fn layout(&self, id: u32, parents: &mut Vec<u32>) -> Result<Vec<&Parameter>> {
        ensure!(parents.len() < 16, "invalid clone graph");
        let m = self.models.get(&id).context("missing catalog model")?;
        let mut out = if let Some(base) = m.parent {
            ensure!(
                base != id && !parents.contains(&base),
                "cyclic QC model inheritance"
            );
            // Retain actual ancestors, including the root where a plugin can be declared.
            parents.push(base);
            self.layout(base, parents)?
        } else {
            Vec::new()
        };
        let inherited = out.len();
        let mut replaced = BTreeSet::new();
        for p in &m.params {
            if let Some(s) = &p.replace {
                let n = s
                    .parse::<usize>()
                    .context("non-numeric parameter override")?;
                ensure!(
                    s == &n.to_string() && n < inherited && replaced.insert(n),
                    "unresolved parameter override"
                );
                out[n] = p;
            } else {
                ensure!(out.len() < 512, "expanded model is too large");
                out.push(p);
            }
        }
        Ok(out)
    }

    fn review(&self, source: &Definition) -> (bool, Value) {
        self.review_fields(source, false)
    }
    fn review_fields(&self, source: &Definition, journal_v1: bool) -> (bool, Value) {
        let mut positions = BTreeMap::<u32, Vec<String>>::new();
        let mut bases = BTreeSet::new();
        let mut licensed = BTreeSet::new();
        let mut gaps = Vec::new();
        let mut selector_changes = Vec::new();
        let mut selectors = 0;
        let mut defaults = 0;
        let mut matched = 0;
        let mut instances = 0;
        source.visit_layout(|at,m,_|{
            instances+=1;
            let id=m.id;
            positions.entry(id).or_default().push(at.clone());
            let Some(entry)=self.models.get(&id) else{
                gaps.push(format!("{at}.model_{id}_not_listed"));
                return;
            };
            if m.name.as_ref().is_some_and(|s| *s!=entry.name){
                gaps.push(format!("{at}.model_name"));
            }
            let mut chain=Vec::new();
            let Ok(layout)=self.layout(id,&mut chain) else{
                gaps.push(format!("{at}.unresolved_model_inheritance"));
                return;
            };
            for key in chain.into_iter().chain([id]){
                let item=&self.models[&key];
                if let Some(base)=item.parent{bases.insert(base);}
                if item.plugin.is_some() && (!journal_v1 || key==id || item.parent.is_some()){licensed.insert(key);}
            }
            // The source has one protected native trailer beyond the catalog.
            if layout.len()+1!=m.parameters.len(){
                gaps.push(format!("{at}.parameter_count"));
                return;
            }
            for (i,(p,c)) in layout.iter().zip(&m.parameters).enumerate(){
                if !p.matches(m,i){
                    gaps.push(format!("{at}.param[{i}].layout"));
                    continue;
                }
                if let Some(reason)=p.control_issue(m,i) {
                    gaps.push(format!("{at}.param[{i}].{reason}"));
                    continue;
                }
                matched+=1;
                if p.selector_change(m, i) {
                    selector_changes.push(format!("{at}.param[{i}]"));
                }
                if c.unit=="mic_selector" {
                    selectors+=1;
                    if matches!(&c.values,States::Shared(Value::String(s)) if Some(s)==p.default.as_ref()){
                        defaults+=1;
                    }
                }
            }
        });
        let ok = gaps.is_empty();
        let mut report = json!({"listed_layouts_match":ok,"issues":gaps,"distinct_models":positions.len(),
            "model_instances":instances,"positions":positions,"inherited_model_ids":bases,
            "plugin_model_ids":licensed,"matched_parameter_positions":matched,
            "mic_selector_positions":selectors,"mic_selectors_matching_catalog_default":defaults,
            "native_trailers_checked_by_source_profile":instances,
            "model_insertion_verified":false,"parameter_ranges_verified":false,
            "entitlements_verified":false,"mic_assets_verified":false});
        // Preserve the review IDs of already supported installations.
        if !selector_changes.is_empty() {
            report["required_selector_changes"] = json!(selector_changes);
        }
        (ok, report)
    }
}

impl Parameter {
    // Source labels disambiguate two microphones. Limit synonyms to
    // reviewed positions so a swapped control remains a layout failure.
    fn label(&self, model: u32, i: usize, source: &str) -> bool {
        self.name.eq_ignore_ascii_case(source)
            || crate::qc::models::control(model, i).is_some_and(|c| {
                c.name == source
                    && c.alias
                        .is_some_and(|[a, k]| a == self.name && k == self.kind)
            })
    }
    fn matches(&self, m: &Model, i: usize) -> bool {
        let c = &m.parameters[i];
        if c.name
            .as_ref()
            .is_some_and(|name| !self.label(m.id, i, name))
        {
            return false;
        }
        match c.unit.as_str() {
            "mic_selector" => self.kind == "string",
            "switch" => matches!(self.kind.as_str(), "switch" | "toggleButton"),
            "selector" => matches!(self.kind.as_str(), "comboBox" | "rotarySwitch" | "switch"),
            "native" => {
                let value = |v: &Value| match self.kind.as_str() {
                    "string" => v.get("string_value").is_some(),
                    "float" | "switch" | "comboBox" | "rotarySwitch" | "int" | "fader"
                    | "floatWithLed" | "toggleButton" | "empty" | "meter" | "grMeter" => {
                        v.get("float_value").is_some()
                    }
                    _ => false,
                };
                match &c.values {
                    States::Shared(v) => value(v),
                    States::Scenes(all) => all.values().all(value),
                }
            }
            _ => matches!(
                self.kind.as_str(),
                "float" | "fader" | "int" | "floatWithLed"
            ),
        }
    }
}
