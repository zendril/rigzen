//! Compare grid cells across validated sources without copying their DSP
//! layouts or granting a write. Disagreeing examples stay unresolved.
use super::super::Cell;
use super::*;
use crate::digest;

struct Variant {
    cell: Cell,
    origins: BTreeSet<(String, String)>,
}

#[derive(Default)]
pub(crate) struct Defaults {
    inputs: BTreeSet<String>,
    placements: Option<BTreeMap<String, Definition>>,
    models: BTreeMap<u32, BTreeMap<String, Variant>>,
}

impl Defaults {
    pub(crate) fn with_placements() -> Self {
        Self {
            placements: Some(BTreeMap::new()),
            ..Self::default()
        }
    }

    // Treat a placement as one indivisible observation. A pool with every
    // requested model may still contain no example of this layout. Model
    // values, lane controls and DSP metadata never come from the target.
    fn rehearse(
        examples: &BTreeMap<String, Definition>,
        target: &Definition,
        grid: &Value,
    ) -> Result<Value> {
        let stored = working::rehearse_stored_ports(target).ok();
        let stage = stored.as_ref().map_or(target, |(d, _)| d);
        let mut report = json!({
            "status":"blocked","simulated":true,"includes_name":false,"includes_midi":false,
            "physical_verification":false,"device_write_allowed":false,"save_verified":false,
            "matching_placements":[],"uses_stored_ports":stored.is_some()
        });
        let mut matched = Vec::new();
        let mut candidates = BTreeMap::new();
        let mut differences = BTreeMap::new();
        for (sha, layout) in examples {
            let shape = checkpoint::placements(stage, layout);
            let matches = shape.is_empty();
            if let Some(diff) = observations::differences(stage, layout, shape) {
                differences.insert(sha, diff);
            }
            if !matches {
                continue;
            }
            // Two titles do not make distinct factory settings.
            let mut unnamed = layout.clone();
            unnamed.name.clone_from(&stage.name);
            matched.push(sha);
            candidates
                .entry(digest(&unnamed.encode()?))
                .or_insert(layout);
        }
        report["matching_placements"] = json!(matched);
        report["placement_differences"] = json!(differences);
        let issues = compute::target_issues(stage, &paths::audit(stage));
        let reason = if !issues.is_empty() {
            report["issues"] = json!(issues);
            "unsupported_source"
        } else if grid["conflicting_models"] != json!([]) {
            "conflicting_models"
        } else if grid["missing_models"] != json!([]) {
            "missing_models"
        } else if candidates.is_empty() {
            "no_matching_placement"
        } else if candidates.len() != 1 {
            "conflicting_placements"
        } else if grid["blocked_cells"] != json!([]) {
            "blocked_cells"
        } else {
            let layout = candidates.values().next().context("missing QC placement")?;
            match adapt::rehearse(stage, layout) {
                Ok(steps) => {
                    report["status"] = json!("matched_except_name_and_midi");
                    report["request_count"] = json!(steps.len());
                    report["windows_readbacks"] = observations::coverage(stage, &steps)?;
                    report["changes"] = json!(steps);
                    if let Some((_, trial)) = stored {
                        report["stored_port_trial"] = trial;
                    }
                    return Ok(report);
                }
                Err(e) => {
                    report["detail"] = json!(e.to_string());
                    "settings_mismatch"
                }
            }
        };
        report["reason"] = json!(reason);
        Ok(report)
    }

    pub(crate) fn insert(&mut self, d: &Definition, key: &str) -> Result<()> {
        adapt::check_template(d, true)?;
        ensure!(
            self.inputs.insert(key.to_owned()),
            "duplicate QC defaults definition"
        );
        // Canonicalize through the native representation so equivalent
        // displayed floats do not cause spurious conflicts.
        let placement = Definition::read(&d.encode()?)?;
        if let Some(examples) = &mut self.placements {
            examples.insert(key.to_owned(), placement.clone());
        }
        for (r, row) in placement.rows.into_iter().enumerate() {
            for (c, placed) in row.cells.into_iter().enumerate() {
                let Some(cell) = placed else { continue };
                let hash = digest(&serde_json::to_vec(&cell)?);
                self.models
                    .entry(cell.model.id)
                    .or_default()
                    .entry(hash)
                    .or_insert_with(|| Variant {
                        cell,
                        origins: BTreeSet::new(),
                    })
                    .origins
                    .insert((key.to_owned(), format!("R{}C{}", r + 1, c + 1)));
            }
        }
        Ok(())
    }

    fn compare(&self, source: &Definition, used: &mut BTreeSet<u32>) -> Result<Value> {
        let details = capabilities(source, false, false)?;
        let mut cells = BTreeMap::new();
        let mut missing = BTreeSet::new();
        let mut conflicts = BTreeSet::new();
        let mut blocked = Vec::new();
        let mut compared = 0;
        let mut protected = 0;
        let mut changes = 0;
        for (r, row) in source.rows.iter().enumerate() {
            for (c, requested) in row.cells.iter().enumerate() {
                let Some(cell) = requested else { continue };
                let at = format!("R{}C{}", r + 1, c + 1);
                let id = cell.model.id;
                used.insert(id);
                let unresolved = |status: &str| json!({"model":id,"status":status});
                let Some(variants) = self.models.get(&id) else {
                    missing.insert(id);
                    cells.insert(at, unresolved("missing"));
                    continue;
                };
                if variants.len() != 1 {
                    conflicts.insert(id);
                    cells.insert(at, unresolved("conflicting_examples"));
                    continue;
                }
                let (hash, v) = variants.first_key_value().unwrap();
                let mut review = adapt::compare_cell(cell, &v.cell, &details["models"][&at])?;
                let count = review["protected_mismatches"].as_array().unwrap().len();
                protected += count;
                changes += review["parameters_with_encoder"].as_array().unwrap().len();
                let bypass = review["bypass_matches"] != true && review["bypass_encoder"] != true;
                let unsupported = count > 0
                    || bypass
                    || review["bypass_metadata_match"] != true
                    || review["model_flags_match"] != true;
                if unsupported {
                    blocked.push(at.clone());
                }
                review["status"] = if unsupported {
                    "unresolved_difference"
                } else {
                    "compared"
                }
                .into();
                review["example_sha256"] = hash.clone().into();
                review["bypass_writer_missing"] = bypass.into();
                compared += 1;
                cells.insert(at, review);
            }
        }
        Ok(
            json!({"cells":cells,"total_cells":cells.len(),"compared_cells":compared,
            "missing_models":missing,"conflicting_models":conflicts,"blocked_cells":blocked,
            "parameters_with_encoder":changes,"protected_parameter_mismatches":protected,
            "source_build_blockers":details["working_build_blockers"],
            "stomp_blockers":details["stomp_blockers"]}),
        )
    }

    pub(crate) fn report<'a>(
        &self,
        targets: impl IntoIterator<Item = (&'a str, &'a Definition)>,
    ) -> Result<Value> {
        ensure!(
            !self.inputs.is_empty(),
            "provide at least one QC defaults definition"
        );
        let mut used = BTreeSet::new();
        let mut rows = BTreeMap::new();
        for (key, d) in targets {
            let mut grid = self.compare(d, &mut used)?;
            if let Some(examples) = &self.placements {
                grid["settings_rehearsal"] = Self::rehearse(examples, d, &grid)?;
            }
            rows.insert(key, grid);
        }
        ensure!(!rows.is_empty(), "expected at least one QC preset");
        let mut models = BTreeMap::new();
        let mut missing = Vec::new();
        let mut conflicts = Vec::new();
        let mut covered = 0;
        for id in &used {
            let mut examples = Vec::new();
            if let Some(variants) = self.models.get(id) {
                for (hash, v) in variants {
                    let origins = v
                        .origins
                        .iter()
                        .map(|(sha, at)| json!({"definition_sha256":sha,"address":at}))
                        .collect::<Vec<_>>();
                    examples.push(json!({"sha256":hash,"origins":origins}));
                }
            }
            match examples.len() {
                0 => missing.push(*id),
                1 => covered += 1,
                _ => conflicts.push(*id),
            }
            models.insert(*id, examples);
        }
        Ok(json!({"format":"rigzen.qc-defaults-comparison","version":1,
            "template_sha256":self.inputs,"presets":rows,"models":models,
            "distinct_models":used.len(),"models_with_consistent_examples":covered,
            "missing_models":missing,"conflicting_models":conflicts,
            "scope":if self.placements.is_some() {"grid_cells_and_settings_rehearsal"}else{"grid_cells_only"},
            "offline_only":true,"device_write_allowed":false,
            "examples_authenticated":false,"layout_verified":false,
            "hardware_ready":false,"audio_verified":false}))
    }
}
