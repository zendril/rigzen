//! Only a completed trial on this QC can bind a factory menu. Keep even
//! unrequested channels in scope so a later manual edit is not lost.
use super::*;
use crate::qc::catalog_mic::Menu;

#[derive(Default)]
pub(super) struct Microphones {
    pub menus: BTreeMap<Slot, BTreeMap<usize, Menu>>,
    pub requested: Settings,
}

impl Microphones {
    pub fn bind(
        &mut self,
        draft: &Draft,
        catalog: &Catalog,
        col: Slot,
        trial: &Trial,
    ) -> Result<()> {
        let id = trial.id;
        let menus = catalog.verified_mics(id);
        for (&index, menu) in &menus {
            ensure!(
                menu.model == id
                    && menu.index == index
                    && catalog_mic::selector(id, &catalog_mic::key(index)) == Some(index)
                    && index < trial.count
                    && trial.probes.iter().all(|p| p.index != index)
                    && menu.choices.contains_key(&menu.default_key),
                "unexpected QC microphone evidence for model {id} selector {index}"
            );
        }
        for (name, value) in &draft.doc.blocks[&binding::at(col)].controls {
            let Some(index) = catalog_mic::selector(id, name) else {
                continue;
            };
            let menu = menus
                .get(&index)
                .context("unverified QC microphone selector")?;
            let key = menu.resolve(value)?;
            if key != menu.default_key {
                // Check the longest possible request ID before selecting a
                // slot. A revision also checks its actual pair of keys.
                menu.packet(u64::MAX, col.row(), col.column(), &menu.default_key, &key)?;
            }
            self.requested.insert((col, Key::Mic(index)), Raw::Mic(key));
        }
        if !menus.is_empty() {
            self.menus.insert(col, menus);
        }
        Ok(())
    }

    pub fn read(
        &self,
        col: Slot,
        grid: &[u8],
        insertion: bool,
        values: &mut Settings,
    ) -> Result<()> {
        let Some(menus) = self.menus.get(&col) else {
            return Ok(());
        };
        for (&index, menu) in menus {
            let (key, _) = menu.project(grid, col.row(), col.column(), &menu.default_key)?;
            ensure!(
                !insertion || key == menu.default_key,
                "unexpected QC insertion microphone at {} selector {index}",
                binding::at(col)
            );
            values.insert((col, Key::Mic(index)), Raw::Mic(key));
        }
        Ok(())
    }

    pub fn menu(&self, col: Slot, index: usize) -> Result<&Menu> {
        self.menus
            .get(&col)
            .and_then(|m| m.get(&index))
            .context("unverified QC microphone selector")
    }
}

impl Binding {
    pub(super) fn control_scope(&self) -> Result<String> {
        // Preserve replay of existing approvals without selector evidence.
        let bytes = if let Some(grid) = self.draft.sidechain_selector.and_then(|s| s.qualified_grid)
        {
            serde_json::to_vec(&(
                &self.controls,
                &self.microphones.menus,
                &self.coupled.scope,
                grid,
            ))?
        } else if !self.coupled.scope.is_empty() {
            serde_json::to_vec(&(&self.controls, &self.microphones.menus, &self.coupled.scope))?
        } else if self.microphones.menus.is_empty() {
            serde_json::to_vec(&self.controls)?
        } else {
            serde_json::to_vec(&(&self.controls, &self.microphones.menus))?
        };
        Ok(digest(&bytes))
    }

    pub(super) fn pin_mic_scope(&self, review: &mut Value) -> Result<()> {
        if !self.microphones.menus.is_empty()
            || !self.coupled.scope.is_empty()
            || self
                .draft
                .sidechain_selector
                .is_some_and(|s| s.qualified_grid.is_some())
        {
            review["control_scope_sha256"] = self.control_scope()?.into();
        }
        Ok(())
    }
}
