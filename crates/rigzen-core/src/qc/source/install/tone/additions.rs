//! Grow an existing chain without manufacturing defaults or replaying its
//! first placement. Derive both projections solely from the two documents.
use super::*;

pub(in crate::qc::source::install) struct Additions {
    // Existing intent plus the new models with no settings. Only these
    // models inherit new values from independent insertion readbacks.
    pub(in crate::qc::source::install) baseline: Tone,
    // Validate any simultaneous changes to existing controls before the
    // first insertion, even though the final settings depend on readback.
    pub(in crate::qc::source::install) existing: Tone,
    pub(in crate::qc::source::install) cells: BTreeMap<String, u32>,
}

impl Tone {
    pub(in crate::qc::source::install) fn grows(&self, prior: &Self) -> bool {
        self.0.blocks.len() > prior.0.blocks.len()
    }

    pub(in crate::qc::source::install) fn additions(&self, prior: &Self) -> Result<Additions> {
        ensure!(
            self.grows(prior) && self.routing() == prior.routing(),
            "add blocks only to empty cells on the current route"
        );
        let mut baseline = prior.clone();
        let mut existing = self.clone();
        let mut cells = BTreeMap::new();
        for (key, block) in &self.0.blocks {
            if prior.0.blocks.contains_key(key) {
                continue;
            }
            ensure!(
                block.latch.is_none(),
                "new footswitch bindings require initial placement"
            );
            existing.0.blocks.remove(key);
            let mut bare = block.clone();
            bare.controls.clear();
            bare.bypass = None;
            baseline.0.blocks.insert(key.clone(), bare);
            cells.insert(key.clone(), block.id);
        }
        prior.require_continuation(&existing)?;
        baseline.require_continuation(self)?;
        Ok(Additions {
            baseline,
            existing,
            cells,
        })
    }
}

impl Additions {
    pub(in crate::qc::source::install) fn fill_empty(
        &self,
        target: &mut Definition,
        observed: &Definition,
    ) -> Result<()> {
        for (key, id) in &self.cells {
            let (r, c) = grid_address(key)?;
            let to = &mut target.rows[r].cells[c];
            let cell = observed.rows[r].cells[c]
                .as_ref()
                .with_context(|| format!("missing insertion at {key}"))?;
            ensure!(
                to.is_none() && cell.model.id == *id,
                "unexpected QC model or occupied cell at {key}"
            );
            *to = Some(cell.clone());
        }
        // The QC computes these from the DSP placement. The insertion
        // verifier already excluded every other change to existing data.
        target.layout_codes = observed.layout_codes;
        Ok(())
    }
}
