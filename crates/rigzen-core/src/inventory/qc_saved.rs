//! Original verified sessions are a separate population. Keep the catalog,
//! unit and duplicate checks private, and publish only catalog model data.
use super::*;
use crate::tone::catalog_session::SavedTone;

pub(super) struct Scope {
    declarations: Option<String>,
    unit: Option<String>,
    saves: BTreeSet<String>,
    observations: BTreeSet<String>,
}

impl Scope {
    pub(super) fn new(book: &Catalog) -> Result<Self> {
        let (declarations, unit) = book.inventory_scope()?;
        Ok(Self {
            declarations,
            unit: unit.map(str::to_owned),
            saves: BTreeSet::new(),
            observations: BTreeSet::new(),
        })
    }

    pub(super) fn count(&self) -> usize {
        self.saves.len()
    }
}

impl Builder {
    /// Accept only a replayed, bound save. Authoring and isolated trial rows
    /// retain their original scope, even when a saved block uses that model.
    pub fn add_qc_save(&mut self, saved: &SavedTone) -> Result<()> {
        let scope = self
            .qc_scope
            .as_mut()
            .context("include a QC catalog before a saved example")?;
        let (declarations, unit) = saved.inventory_scope()?;
        ensure!(
            Some(&declarations) == scope.declarations.as_ref()
                && scope.unit.as_deref().is_none_or(|id| id == unit),
            "different QC inventory catalog or unit"
        );
        let proof = saved.receipt();
        ensure!(
            proof["format"] == "rigzen.qc.catalog-saved"
                && proof["version"] == 1
                && proof["saved"] == true
                && proof["create_count"] == 1
                && proof["selection_count"] == 2
                && proof["persisted_across_recall"] == true
                && proof["working_settings_match"] == true
                && proof["unrelated_records_unchanged"] == 255
                && proof["all_records_unchanged_during_recall"] == 256,
            "requires a verified original QC save, departure and recall"
        );
        let id = proof["save_id"].as_str().context("missing QC save ID")?;
        let reads = proof["evidence_sha256"]
            .as_str()
            .context("missing QC recall evidence")?;
        ensure!(
            scope.count() < 99 && !scope.saves.contains(id) && !scope.observations.contains(reads),
            "duplicate or excessive QC saves"
        );
        let mut blocks: Vec<_> = saved.inventory_blocks().collect();
        ensure!(!blocks.is_empty(), "empty saved QC example");
        // Include repeated instances without publishing their grid order.
        blocks.sort_unstable();
        let n = scope.count() + 1;
        let stages = Stages {
            author: Supported,
            live: Supported,
            scene: NotApplicable,
            save: Supported,
            recall: Supported,
            ..Stages::default()
        };
        self.rows.push(Row::new(
            format!("qc/saved/{n:02}"),
            "qc_save",
            "Quad Cortex",
            "Catalog session",
            stages,
            "verified_working_recall",
            json!({"save_example":n,"blocks":blocks.len(),"departure_verified":true,
                "working_settings_match":true,"unrelated_records_unchanged":255,
                "all_records_unchanged_during_recall":256,"independent_saved_bytes_verified":false}),
        ));
        for (i, (id, model)) in blocks.into_iter().enumerate() {
            self.rows.push(Row::new(
                format!("qc/saved/{n:02}/block/{:02}", i + 1),
                "qc_saved_block",
                model,
                &format!("Model {id}"),
                stages,
                "verified_working_recall",
                json!({"save_example":n,"model_id":id,"working_settings_match":true}),
            ));
        }
        self.scopes.insert(
            format!("qc/saved/{n:02}"),
            profile::hash(&(id, reads, unit, declarations))?,
        );
        scope.unit.get_or_insert_with(|| unit.to_owned());
        scope.saves.insert(id.to_owned());
        scope.observations.insert(reads.to_owned());
        Ok(())
    }
}
