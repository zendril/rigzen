//! Project edits onto copies of actual native snapshots. A saved file,
//! insertion default or accepted device write cannot be inferred from this.
use super::*;
use crate::qc::{Catalog, decode_binary, source::repository::Trial};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default, Serialize)]
struct Observed {
    occurrences: usize,
    matching_counts: usize,
    shared_changes: usize,
    projected_keys: BTreeSet<String>,
    skipped_fields: usize,
    reviewed_model: bool,
}

impl Catalog {
    /// Accept a bounded stream so a batch of private observations need
    /// never be resident at once. Duplicate files do not increase coverage.
    pub fn rehearse_grids(
        &self,
        grids: impl IntoIterator<Item = Result<Vec<u8>>>,
    ) -> Result<Value> {
        let mut unique = BTreeSet::new();
        let mut models = BTreeMap::<u32, Observed>::new();
        let mut trials = BTreeMap::<u32, Option<Trial>>::new();
        let mut files = 0;
        for data in grids {
            files += 1;
            ensure!(files <= 4096, "too many QC observations");
            let data = data?;
            if !unique.insert(crate::digest(&data)) {
                continue;
            }
            let grid = decode_binary(&data)?;
            ensure!(
                grid.chains.len() == 4
                    && grid.bypass.len() == 4
                    && grid.chains.iter().all(|r| r.models.len() == 8)
                    && grid.bypass.iter().all(|r| r.columns.len() == 8),
                "expected a complete QC grid"
            );
            for (r, row) in grid.chains.iter().enumerate() {
                for (c, cell) in row.models.iter().enumerate() {
                    let id = cell.hash;
                    if id == 0 {
                        continue;
                    }
                    let m = models.entry(id).or_default();
                    m.occurrences += 1;
                    m.reviewed_model = crate::qc::models::model(id).is_some();
                    if self.native_parameter_count(id).ok() != Some(cell.params.len()) {
                        continue;
                    }
                    m.matching_counts += 1;
                    let Some(t) = trials.entry(id).or_insert_with(|| self.trial(id).ok()) else {
                        continue;
                    };
                    for p in &t.probes {
                        let index = p.index;
                        let Ok((from, edited)) =
                            compare::scalar_at(&data, r, c, id, index, p.target)
                        else {
                            m.skipped_fields += 1;
                            continue;
                        };
                        if from == p.target {
                            m.skipped_fields += 1;
                            continue;
                        }
                        let target = rehearse_scalar(1, r as u8, c as u8, index, p.target)?;
                        let after = decode_binary(&edited)?;
                        let values = &after.chains[r].models[c].params[index].param_values;
                        ensure!(
                            values.len() == 8
                                && values.iter().all(|v| v
                                    .normalized()
                                    .is_ok_and(|n| n.to_bits() == target.to_bits())),
                            "projected QC setting missed its address"
                        );
                        let restore = rehearse_scalar(2, r as u8, c as u8, index, from)?;
                        let (read, reversed) =
                            compare::scalar_at(&edited, r, c, id, index, restore)?;
                        ensure!(
                            read.to_bits() == target.to_bits() && reversed == data,
                            "projected QC edit did not reverse exactly"
                        );
                        m.shared_changes += 1;
                        m.projected_keys.insert(p.key.clone());
                    }
                }
            }
        }
        ensure!(files > 0, "supply a native QC grid");
        let changed = models.values().filter(|m| m.shared_changes != 0).count();
        Ok(json!({"format":"rigzen.qc.grid-rehearsal","version":1,
            "catalog_sha256":self.draft_sha(),"device_access":false,"device_writes":0,
            "grids":files,"distinct_grids":unique.len(),"model_count":models.len(),
            "matching_parameter_counts":models.values().filter(|m| m.occurrences == m.matching_counts).count(),
            "models_with_projections":changed,
            "outside_registry_with_projections":models.values().filter(|m| !m.reviewed_model && m.shared_changes != 0).count(),
            "distinct_control_keys":models.values().map(|m|m.projected_keys.len()).sum::<usize>(),
            "edits_and_reversals":models.values().map(|m|m.shared_changes).sum::<usize>(),
            "models":models}))
    }
}
