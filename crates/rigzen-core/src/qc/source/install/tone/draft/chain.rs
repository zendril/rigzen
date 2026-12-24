//! Single-operation authoring against a complete validated draft. Keep the
//! proposed YAML separate from session approval and hardware capabilities.
use super::*;

#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
enum Edit {
    Insert { at: String, block: Block },
    Move { at: String, to: String },
    Remove { at: String },
    Collapse { at: String },
    Unlink { at: String },
    Replace { at: String, block: Block },
}

impl Edit {
    fn apply(&self, doc: &mut Document) -> Result<()> {
        let cells = &mut doc.blocks;
        match self {
            Self::Insert { at, block } => {
                ensure!(
                    !cells.contains_key(at),
                    "choose an empty QC cell for insertion"
                );
                cells.insert(at.clone(), block.clone());
            }
            Self::Move { at, to } => {
                ensure!(!cells.contains_key(to), "choose an empty QC destination");
                let old = cells
                    .remove(at)
                    .context("choose an existing QC model to move")?;
                cells.insert(to.clone(), old);
            }
            Self::Collapse { at } | Self::Unlink { at } => {
                doc.retire(at, matches!(self, Self::Unlink { .. }))?;
            }
            Self::Remove { at } => {
                cells
                    .remove(at)
                    .context("choose an existing QC model to remove")?;
                ensure!(!cells.is_empty(), "keep at least one model in the QC tone");
            }
            Self::Replace { at, block } => {
                let old = cells
                    .get_mut(at)
                    .context("choose an existing QC model to replace")?;
                ensure!(
                    old.id != block.id,
                    "use a control revision to edit the same QC model"
                );
                *old = block.clone();
            }
        }
        Ok(())
    }

    /// A shared bypass and, for replacements, one immediately adjacent
    /// insertion keep all other models in signal order. Never auto-apply.
    fn alternative(&self, source: &Draft, catalog: &Catalog) -> Result<Option<Value>> {
        let (at, replacement) = match self {
            Self::Remove { at } => (at, None),
            Self::Replace { at, block } => (at, Some(block)),
            _ => return Ok(None),
        };
        let (row, col) = grid_address(at)?;
        let mut doc = source.doc.clone();
        let old = doc.blocks.get_mut(at).context("missing original model")?;
        if row != 0
            || old
                .bypass
                .as_ref()
                .is_some_and(|v| v.as_bool() != Some(false))
        {
            return Ok(None);
        }
        old.bypass = Some(true.into());
        let mut proposal = json!({"operation":"bypass","at":at,"retained_id":old.id,
            "keeps_original":true,"requires_fresh_preview":true,"device_write_allowed":false,
            "audio_verified":false,"dsp_capacity_confirmed":false});
        if let Some(block) = replacement {
            let Some(empty) = [col + 2, col]
                .into_iter()
                .filter(|n| (1..=8).contains(n))
                .map(|n| format!("R1C{n}"))
                .find(|candidate| !doc.blocks.contains_key(candidate))
            else {
                return Ok(None);
            };
            proposal["operation"] = "bypass_and_insert".into();
            proposal["insert_at"] = json!(empty);
            Self::Insert {
                at: empty,
                block: block.clone(),
            }
            .apply(&mut doc)?;
        }
        let Ok(candidate) = Draft::parse(&serde_json::to_vec(&doc)?, catalog) else {
            return Ok(None);
        };
        // Check the actual supported bypass, control and insertion encoders.
        // A missing or incomplete trial never confers live permissions.
        let Ok(test) = catalog_session::rehearse(catalog, source, &candidate) else {
            return Ok(None);
        };
        proposal["working_scope_checked"] = test["working_scope_checked"].clone();
        proposal["definition_id"] = candidate.id()?.into();
        proposal["yaml"] = candidate.yaml()?.into();
        Ok(Some(proposal))
    }
}

impl Draft {
    /// Apply the same strict YAML / JSON input rules as other adjustments.
    pub fn parse_chain_edit(raw: &[u8]) -> Result<Value> {
        crate::source::change_document(raw)
    }

    pub fn chain(&self, catalog: &Catalog, edit: &Value) -> Result<Value> {
        Ok(self.chain_revision(catalog, edit)?.1)
    }

    pub(in crate::qc::source::install::tone) fn chain_revision(
        &self,
        catalog: &Catalog,
        edit: &Value,
    ) -> Result<(Self, Value)> {
        let edit: Edit = crate::source::change_document(&serde_json::to_vec(edit)?)?;
        let mut doc = self.doc.clone();
        edit.apply(&mut doc)?;
        let next = Self::parse(&serde_json::to_vec(&doc)?, catalog)?;
        let grid = DraftGrid {
            current: Some(self.clone()),
            ..DraftGrid::default()
        };
        let mut report = grid.preview(&next)?;
        report["format"] = "rigzen.tone.chain".into();
        // No session checkpoint or approval is created by a draft transform.
        let fields = report.as_object_mut().context("missing QC draft report")?;
        for key in ["preview_id", "revision", "can_apply"] {
            fields.remove(key);
        }
        report["yaml"] = next.yaml()?.into();
        report["requires_fresh_preview"] = true.into();
        report["device_writes"] = 0.into();
        report["insertion_only"] = matches!(edit, Edit::Insert { .. }).into();
        report["verified_structural_operations"] =
            json!(self.verified_structural_operations(catalog));
        if let Some(alternative) = edit.alternative(self, catalog)? {
            report["alternative"] = alternative;
        }
        Ok((next, report))
    }

    /// The attached MCP session, CLI proposal and connected planner use
    /// precisely the same set of operation proofs for this layout.
    pub fn verified_structural_operations(
        &self,
        catalog: &Catalog,
    ) -> BTreeSet<crate::qc::wire::StructuralTest> {
        if !self.doc.protected_plugins.is_empty()
            || self
                .doc
                .lanes
                .contains_key(super::super::catalog_session::stereo::AT)
        {
            BTreeSet::new()
        } else if self.doc.splits().next().is_some() {
            catalog.verified_parallel_structural_operations()
        } else {
            catalog.verified_structural_operations().clone()
        }
    }
}
