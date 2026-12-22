//! Looper X configuration is separate from all versioned model sweeps.
//! Each menu needs its own complete trial on the same device.
use super::{verification::Probe, *};
use crate::qc::{preset::Block, wire::catalog_compare};

mod layout;
#[cfg(test)]
mod tests;

pub(super) const ID: u32 = 27000;
const MENUS: [usize; 8] = [13, 14, 15, 16, 18, 20, 21, 22];

impl Catalog {
    pub(in crate::qc) fn looper_trial(&self) -> Result<Trial> {
        layout::require(&self.0.definitions)?;
        let mut trial = self.trial(ID)?;
        let spec = self.spec(ID)?;
        let fields = spec.fields.context("missing Looper X fields")?;
        trial.probes.clear();
        for index in MENUS {
            let field = fields
                .iter()
                .find(|f| f.index == index)
                .context("missing Looper X configuration menu")?;
            let Domain::Choice { choices, base: 0 } = &field.domain else {
                anyhow::bail!("unexpected Looper X menu")
            };
            let declared = field
                .catalog_default
                .context("missing Looper X default")?
                .parse()?;
            let p = Probe::choice(
                index,
                field.key.clone(),
                choices.iter().map(|v| json!(v)).collect(),
                None,
                declared,
                0,
            )
            .context("invalid Looper X default")?;
            ensure!(
                p.matches_insertion(initial(index)),
                "unexpected Looper X menu default"
            );
            trial.probes.push(p);
        }
        Ok(trial)
    }

    pub(super) fn looper_menu_verified(&self, key: &str) -> bool {
        self.1
            .get(&ID)
            .and_then(|m| m.settings.get(key))
            .is_some_and(|v| v["verified_menu"].is_array())
    }

    // Keep v5 and v6 candidates unchanged even after adding menu evidence.
    pub(super) fn session_extras(&self, id: u32, gated: bool) -> Result<Trial> {
        if id == ID
            && self
                .1
                .get(&ID)
                .is_some_and(|m| m.settings.keys().any(|k| self.looper_menu_verified(k)))
        {
            let mut t = self.looper_trial()?;
            t.probes.retain(|p| self.looper_menu_verified(&p.key));
            Ok(t)
        } else {
            let mut t = if gated {
                self.gated_trial(id)?
            } else {
                self.extended_trial(id)?
            };
            if self.cabinet_verified(id) {
                for p in self.cabinet_trial(id)?.probes {
                    if !t
                        .probes
                        .iter()
                        .any(|q| q.index == p.index && q.key == p.key)
                    {
                        t.probes.push(p);
                    }
                }
            } else if models::model(id).is_some_and(|m| m.tone_mic_menu)
                && self
                    .1
                    .get(&id)
                    .is_some_and(|m| mic_bypass::KEYS.iter().all(|k| m.settings.contains_key(*k)))
            {
                t.probes.extend(self.mic_bypass_trial(id)?.probes);
            }
            if self.room_verified(id) {
                t.probes.extend(self.room_trial(id)?.probes);
            }
            self.extend_two_switch_session(&mut t)?;
            Ok(t)
        }
    }
}

// These are insertion checks, never destinations for writes. The hidden
// commands, Grid routing, clock start, filters and trailer stay untouched.
fn initial(index: usize) -> f32 {
    match index {
        8 | 9 | 11 | 13..=16 => 1.,
        12 => (1_f64 / 3.).powf(1.8018) as f32,
        _ => 0.,
    }
}

impl Trial {
    pub(in crate::qc) fn looper_choices(&self) -> Result<Vec<(Value, f32)>> {
        let [p] = self.probes.as_slice() else {
            anyhow::bail!("choose exactly one reviewed Looper X menu")
        };
        ensure!(
            self.id == ID
                && self.count == 23
                && MENUS.contains(&p.index)
                && !self.bypass_test
                && self.bypass.is_none()
                && self.assets.is_empty()
                && p.gate.is_none(),
            "invalid Looper X trial scope"
        );
        let menu = p.extended.as_ref().context("missing Looper X menu")?;
        menu.labels
            .iter()
            .map(|v| Ok((v.clone(), menu.encode(v)?)))
            .collect()
    }

    fn guarded_looper(&self) -> bool {
        self.id == ID && self.probes.iter().any(|p| p.extended.is_some())
    }

    pub(in crate::qc) fn synthetic_looper(&self, block: &mut Block) {
        if self.guarded_looper() {
            for (index, field) in block.params.iter_mut().enumerate() {
                field
                    .param_values
                    .fill(crate::qc::preset::ParamValue::from_float(initial(index)));
            }
        }
    }

    /// Before the first change check the entire fresh insertion. Also guard
    /// revisions so no menu request follows a transport, route or clock change.
    pub(in crate::qc) fn check_looper(
        &self,
        bytes: &[u8],
        row: usize,
        column: usize,
        insertion: bool,
    ) -> Result<()> {
        if !self.guarded_looper() {
            return Ok(());
        }
        let grid = crate::qc::decode_binary(bytes)?;
        let block = grid
            .chains
            .get(row)
            .and_then(|r| r.models.get(column))
            .context("missing Looper X")?;
        let mask = grid
            .bypass
            .get(row)
            .and_then(|r| r.columns.get(column))
            .context("missing Looper X mask")?;
        ensure!(
            block.hash == ID
                && block.params.len() == 24
                && !block.notify_flag.unwrap_or(false)
                && block.expression_bypass_info.is_empty()
                && block
                    .bypass_expression
                    .iter()
                    .all(|e| e.expression.unwrap_or(0) == 0)
                && mask.scene_mode == Some(false)
                && mask.scenes.len() == 8
                && mask.scenes.iter().all(|s| !s.bypass),
            "unexpected Looper X layout, assignment or bypass"
        );
        for index in 0..24 {
            let table = catalog_compare::numeric_table(bytes, row, column, ID, index, false)?;
            if insertion || !self.probes.iter().any(|p| p.index == index) {
                ensure!(
                    table.values[0].to_bits() == initial(index).to_bits(),
                    "unexpected Looper X state at index {index}. Stop and inspect the grid"
                );
            }
        }
        Ok(())
    }
}
