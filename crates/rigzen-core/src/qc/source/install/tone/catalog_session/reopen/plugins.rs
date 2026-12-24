//! A plugin on the selected QC is not evidence that its license, settings,
//! source or bypass can be recreated. Expose only measured local scalars.
//! The original and every successor retain the entire native plugin cells.
use super::*;
use crate::qc::{
    edit::{fields, messages, number},
    preset::Preset,
};

pub(super) fn protect(
    base: &Binding,
    grid: &Preset,
    bytes: &[u8],
    catalog: &Catalog,
) -> Result<Binding> {
    let mut doc = base.draft.doc.clone();
    for (&slot, trial) in &base.blocks {
        let (r, c) = (usize::from(slot.row()), usize::from(slot.column()));
        let source = &grid.chains[r].models[c];
        let at = binding::at(slot);
        if trial.plugin {
            let bypass = &grid.bypass[r].columns[c];
            ensure!(
                source.hash == trial.id
                    && !catalog.spec(trial.id)?.plugins.is_empty()
                    && trial.assets.is_empty()
                    && source.sidechain_source_flag == Some(false)
                    && source.sidechain_sink_flag == Some(false)
                    && source
                        .params
                        .iter()
                        .all(|p| p.param_values.len() == SCENES.len())
                    && bypass.scenes.len() == SCENES.len()
                    && bypass
                        .scene_mode
                        .is_some_and(|mode| mode || bypass.scenes.windows(2).all(|w| w[0] == w[1])),
                "unsupported protected QC plugin or bypass layout at {at} (model {})",
                trial.id
            );
            doc.protected_plugins.insert(at, trial.id);
            continue;
        }
        let cell = doc.blocks.get_mut(&at).context("missing local QC block")?;
        for probe in &trial.probes {
            let scale = &base.controls[&slot].numeric[&probe.key];
            let param = source
                .params
                .get(probe.index)
                .context("missing QC parameter")?;
            if !scale.measured_numeric() || param.scene_mode {
                continue;
            }
            // Verify the existing native field with the same scalar reader
            // that will check the eventual write. Never round a hidden value.
            let (from, _) = compare::scalar_at(bytes, r, c, trial.id, probe.index, probe.target)
                .with_context(|| format!("checking {at} {}", probe.key))?;
            let value = scale.value(from);
            if value.is_number() && scale.check_step(from).is_ok() {
                cell.controls.insert(probe.key.clone(), value);
            }
        }
    }
    ensure!(
        doc.blocks.values().any(|b| !b.controls.is_empty()),
        "QC plugins are protected at {:?}. No exact shared local numeric controls have matching trial evidence",
        doc.protected_plugins
    );
    let draft = Draft::parse(&serde_json::to_vec(&doc)?, catalog)?;
    Binding::checked(&draft, catalog, Purpose::Working)
}

/// Inspect positional wire messages. Decoded equality would discard unknown
/// fields and default encodings, including stored bypass flags.
fn pinned<'a>(draft: &Draft, bytes: &'a [u8]) -> Result<Vec<&'a [u8]>> {
    let root = fields(bytes, 0..bytes.len())?;
    let lanes = messages(&root, 11)?;
    let bypass = messages(&root, 18)?;
    ensure!(
        lanes.len() == 4 && bypass.len() == 4,
        "incomplete protected QC rows"
    );
    let mut result = Vec::new();
    for (at, &id) in &draft.doc.protected_plugins {
        let (r, c) = crate::qc::source::grid_address(at)?;
        let cells = messages(&fields(bytes, lanes[r].clone())?, 5)?;
        let flags = messages(&fields(bytes, bypass[r].clone())?, 1)?;
        ensure!(
            cells.len() == 8
                && flags.len() == 8
                && number(bytes, &fields(bytes, cells[c].clone())?, 1)? == u64::from(id),
            "protected QC model or bypass address changed at {at}"
        );
        result.push(&bytes[cells[c].clone()]);
        result.push(&bytes[flags[c].clone()]);
    }
    Ok(result)
}

impl Reopened {
    pub(super) fn require_portable(&self) -> Result<()> {
        ensure!(
            self.draft().doc.protected_plugins.is_empty(),
            "QC plugin cells are protected for this visit. Saving, varying or reconstructing this preset is unavailable"
        );
        Ok(())
    }

    pub(super) fn describe_plugins(&self, report: &mut Value) {
        if !self.draft().doc.protected_plugins.is_empty() {
            report["protected_plugins"] = json!(self.draft().doc.protected_plugins);
            report["shared_local_numeric_only"] = true.into();
            report["requires_identical_native_catalog"] = true.into();
            report["licenses_confirmed"] = false.into();
            report["permits_variation"] = false.into();
            report["working_only"] = true.into();
        }
    }

    pub(super) fn check_plugins(&self, sample: &CreatedGrid) -> Result<()> {
        if !self.draft().doc.protected_plugins.is_empty() {
            // Matching model declarations do not establish entitlement.
            // Keep the original native catalog, including opaque tokens,
            // even when an ordinary visit would allow all tokens to rotate.
            if sample.target_data().1 != self.source.target_data().1 {
                let doc = &self.draft().doc;
                let locals: BTreeMap<_, _> = doc
                    .blocks
                    .iter()
                    .filter(|(at, _)| !doc.protected_plugins.contains_key(*at))
                    .map(|(at, block)| (at, block.controls.len()))
                    .collect();
                anyhow::bail!(
                    "protected QC visit blocked. The native catalog must remain byte-identical across all observations, including opaque tokens. Protected plugin cells and model IDs {:?}. Candidate shared local control counts by cell {locals:?}. No plugin license inferred. Keep the working preset intact",
                    doc.protected_plugins
                );
            }
            ensure!(
                self.baseline == Baseline::Adopted
                    && pinned(self.draft(), self.source.working_grid())?
                        == pinned(self.draft(), sample.working_grid())?,
                "QC plugin bytes or bypass changed. Keep the working preset intact"
            );
        }
        Ok(())
    }

    pub(super) fn check_plugin_revision(
        &self,
        next: &Binding,
        delta: &Delta,
        actual: &Settings,
    ) -> Result<()> {
        if self.draft().doc.protected_plugins.is_empty() {
            return Ok(());
        }
        let same_assets = self.draft().doc.blocks.iter().all(|(at, block)| {
            next.draft
                .doc
                .blocks
                .get(at)
                .is_some_and(|b| b.assets == block.assets)
        });
        let same_locked = actual
            .iter()
            .all(|(k, v)| matches!(k.1, Key::Numeric(_, None)) || self.actual.get(k) == Some(v));
        let local_only = delta.steps.iter().all(|step| {
            let Step::Edit((slot, Key::Numeric(key, None)), Raw::Number(_)) = step else {
                return false;
            };
            next.blocks.get(slot).is_some_and(|b| !b.plugin)
                && next.controls[slot]
                    .numeric
                    .get(key)
                    .is_some_and(|v| v.measured_numeric())
        });
        ensure!(
            same_assets
                && same_locked
                && local_only
                && pinned(self.draft(), self.source.working_grid())?
                    == pinned(&next.draft, &delta.projected)?,
            "protected QC plugins permit only measured shared local numeric edits"
        );
        Ok(())
    }
}
