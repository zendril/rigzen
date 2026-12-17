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
    models: BTreeMap<u32, BTreeMap<String, Variant>>,
}

impl Defaults {
    pub(crate) fn insert(&mut self, d: &Definition, key: &str) -> Result<()> {
        adapt::check_template(d, true)?;
        ensure!(
            self.inputs.insert(key.to_owned()),
            "duplicate QC defaults definition"
        );
        // Canonicalize through the native representation so equivalent
        // displayed floats do not cause spurious conflicts.
        let placement = Definition::read(&d.encode()?)?;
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
            rows.insert(key, self.compare(d, &mut used)?);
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
            "scope":"grid_cells_only","offline_only":true,"device_write_allowed":false,
            "examples_authenticated":false,"layout_verified":false,
            "hardware_ready":false,"audio_verified":false}))
    }
}
