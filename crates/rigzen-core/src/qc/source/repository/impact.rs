//! Attribute catalog drift to the source positions that actually depend on
//! each definition. Project both sides through the same pinned source types.
//! A locally unchanged parameter list never waives a catalog-wide failure.
use super::*;
type Users = BTreeMap<String, Vec<String>>;

pub(super) fn fields(a: &Parameter, b: &Parameter) -> BTreeSet<String> {
    let mut changed = BTreeSet::new();
    for (key, different) in [
        ("name", a.name != b.name),
        ("type", a.kind != b.kind),
        ("replaces", a.replace != b.replace),
        ("defaultValue", a.default != b.default),
    ] {
        if different {
            changed.insert(key.to_string());
        }
    }
    for key in a.fields.keys().chain(b.fields.keys()) {
        if a.fields.get(key) != b.fields.get(key) {
            changed.insert(key.clone());
        }
    }
    changed
}

impl Index {
    fn dependencies(&self, id: u32) -> BTreeSet<u32> {
        let mut result = BTreeSet::new();
        let mut next = Some(id);
        while let Some(n) = next {
            if !result.insert(n) || result.len() >= 16 {
                break;
            }
            next = self.models.get(&n).and_then(|m| m.parent);
        }
        result
    }

    fn assess(&self, d: &Definition) -> Value {
        let (ok, r) = self.review(d);
        let selectors = r
            .get("required_selector_changes")
            .cloned()
            .unwrap_or_else(|| json!([]));
        let mics = r["mic_selector_positions"] == r["mic_selectors_matching_catalog_default"];
        json!({"source_checks_match":ok&&selectors==json!([])&&mics,"layout_issues":r["issues"],
            "required_selector_changes":selectors,"mic_defaults_match":mics,
            "plugin_model_ids":r["plugin_model_ids"],"inherited_model_ids":r["inherited_model_ids"]})
    }

    fn model_delta(&self, next: &Self, id: u32, users: &Users) -> Option<Value> {
        let before = self.dependencies(id);
        let after = next.dependencies(id);
        let changed = before
            .union(&after)
            .filter(|n| self.model_encodings.get(n) != next.model_encodings.get(n))
            .copied()
            .collect::<Vec<_>>();
        let prior = self.layout(id, &mut vec![]).ok();
        let current = next.layout(id, &mut vec![]).ok();
        if prior.is_some() && current.is_some() && changed.is_empty() {
            return None;
        }
        let mut attributes = Vec::new();
        if let (Some(a), Some(b)) = (self.models.get(&id), next.models.get(&id)) {
            for (key, different) in [
                ("name", a.name != b.name),
                ("clones", a.parent != b.parent),
                ("plugin_id", a.plugin != b.plugin),
                ("sku", a.sku != b.sku),
            ] {
                if different {
                    attributes.push(key);
                }
            }
        }
        let mut edits = vec![];
        if let (Some(a), Some(b)) = (&prior, &current) {
            for i in 0..a.len().max(b.len()) {
                match (a.get(i), b.get(i)) {
                    (Some(left), Some(right)) => {
                        let keys = fields(left, right);
                        if !keys.is_empty() {
                            edits.push(json!({"index":i,"change":"modified","fields":keys}));
                        }
                    }
                    (None, Some(_)) => edits.push(json!({"index":i,"change":"added"})),
                    (Some(_), None) => edits.push(json!({"index":i,"change":"removed"})),
                    _ => unreachable!(),
                }
            }
        }
        let status = if prior.is_none() || current.is_none() {
            "missing_or_unresolved_layout"
        } else if !edits.is_empty() {
            "resolved_controls_changed"
        } else if !attributes.is_empty() {
            "model_metadata_changed"
        } else {
            "dependency_bytes_changed"
        };
        Some(
            json!({"status":status,"used_by":users,"dependencies_before":before,
            "dependencies_after":after,"changed_dependencies":changed,
            "parameters_before":prior.map(|v|v.len()),"parameters_after":current.map(|v|v.len()),
            "model_fields":attributes,"parameters":edits}),
        )
    }
}

impl Repository {
    pub(crate) fn impact(
        &self,
        next: &Self,
        presets: &BTreeMap<String, Definition>,
    ) -> Result<Value> {
        ensure!(
            !presets.is_empty(),
            "catalog comparison requires at least one QC preset"
        );
        let a = self
            .index
            .as_ref()
            .context("unrecognized earlier QC catalog")?;
        let b = next
            .index
            .as_ref()
            .context("unrecognized later QC catalog")?;
        let uniform = self.compare(next);
        let added = b
            .models
            .keys()
            .filter(|id| !a.models.contains_key(id))
            .copied()
            .collect::<Vec<_>>();
        let removed = a
            .models
            .keys()
            .filter(|id| !b.models.contains_key(id))
            .copied()
            .collect::<Vec<_>>();
        let changed = a
            .model_encodings
            .iter()
            .filter_map(|(n, hash)| {
                b.model_encodings
                    .get(n)
                    .is_some_and(|other| other != hash)
                    .then_some(*n)
            })
            .collect::<Vec<_>>();
        let mut usage = BTreeMap::<u32, Users>::new();
        let mut checks = BTreeMap::new();
        let mut blocked = BTreeSet::new();
        for (key, d) in presets {
            d.visit_layout(|pos, m, _| {
                usage
                    .entry(m.id)
                    .or_default()
                    .entry(key.clone())
                    .or_default()
                    .push(pos)
            });
            let initial = a.assess(d);
            let later = b.assess(d);
            if initial["source_checks_match"] != true || later["source_checks_match"] != true {
                blocked.insert(key);
            }
            checks.insert(key, json!({"before":initial,"after":later}));
        }
        let mut impacted = BTreeSet::new();
        let mut changes = BTreeMap::new();
        for (&id, users) in &usage {
            if let Some(change) = a.model_delta(b, id, users) {
                impacted.extend(users.keys());
                changes.insert(id, change);
            }
        }
        let stable = uniform.compatible && changes.is_empty() && blocked.is_empty();
        Ok(
            json!({"format":"rigzen.qc-catalog-diff","version":1,"offline_only":true,
            "catalog":uniform.report,"stable_for_source_review":stable,
            "required_models":usage.len(),"added_models":added,"removed_models":removed,
            "changed_model_definitions":changed,"required_model_issues":changes,
            "presets_with_dependency_changes_or_missing_models":impacted,"presets_with_profile_issues":blocked,
            "presets":checks,"firmware_detected":false,"migration_approved":false,
            "device_write_allowed":false,"hardware_acceptance_passed":false}),
        )
    }
}
