//! A Multivoicer preset is one logical change. A selector alone does not
//! authorize the QC to replace the player's four voice parameters.
use super::*;

const MODEL: u32 = 18012;
const KEYS: [&str; 2] = ["VOICING", "MIDI CH"];

#[derive(PartialEq, serde::Serialize)]
pub(super) struct Group {
    fields: [(usize, f32, f32); 5],
    labels: BTreeMap<String, Value>,
    pub restore_writes: Option<usize>,
}

#[derive(Default)]
pub(super) struct Groups {
    pub scope: BTreeMap<Slot, BTreeMap<String, Group>>,
    pub requested: Settings,
}

impl Groups {
    pub fn bind(
        &mut self,
        catalog: &Catalog,
        column: Slot,
        model: u32,
        values: &mut BTreeMap<String, Value>,
    ) -> Result<()> {
        if model != MODEL
            || KEYS
                .iter()
                .all(|k| catalog.multivoicer_restore_writes(k).is_none())
        {
            return Ok(());
        }
        let groups = self.scope.entry(column).or_default();
        let mut active = None;
        for name in KEYS {
            let trial = catalog.multivoicer_group(name)?;
            let enabled = values.get(name).is_some_and(|value| value != "Off");
            let restore_writes = catalog.multivoicer_restore_writes(name);
            if enabled {
                ensure!(
                    active.is_none() && restore_writes.is_some(),
                    "provide a verified Multivoicer change and restoration trial for {name}"
                );
                active = Some(name.to_owned());
                for (key, value) in &trial.observed {
                    ensure!(
                        values.remove(key).as_ref() == Some(value),
                        "include all five observed Multivoicer settings for {name}"
                    );
                }
            } else {
                values.remove(name);
            }
            groups.insert(
                name.into(),
                Group {
                    fields: trial.fields,
                    labels: trial.observed,
                    restore_writes,
                },
            );
        }
        self.requested
            .insert((column, Key::Multivoicer), Raw::Multivoicer(active));
        Ok(())
    }

    pub fn insert_defaults(&self, column: Slot, block: &mut crate::qc::preset::Block) {
        if let Some(groups) = self.scope.get(&column) {
            for group in groups.values() {
                for (index, initial, _) in group.fields {
                    block.params[index]
                        .param_values
                        .fill(crate::qc::preset::ParamValue::from_float(initial));
                }
            }
        }
    }

    /// A retained, partially overridden, assigned or mixed group is
    /// intentionally outside the editable states, even with both menus Off.
    pub fn inspect(
        &self,
        column: Slot,
        bytes: &[u8],
        insertion: bool,
        values: &mut Settings,
    ) -> Result<()> {
        let Some(groups) = self.scope.get(&column) else {
            return Ok(());
        };
        let mut active = None;
        for (name, group) in groups {
            let mut matching = 0;
            for (index, original, target) in group.fields {
                let table = compare::numeric_table(
                    bytes,
                    column.row().into(),
                    column.column().into(),
                    MODEL,
                    index,
                    false,
                )?;
                table.require_shared(bytes)?;
                let bits = table.values[0].to_bits();
                if bits == target.to_bits() {
                    matching += 1;
                } else {
                    ensure!(
                        bits == original.to_bits(),
                        "unsupported Multivoicer state at {index}"
                    );
                }
            }
            if matching > 0 {
                ensure!(
                    !insertion
                        && matching == 5
                        && active.is_none()
                        && group.restore_writes.is_some(),
                    "unexpected or incomplete Multivoicer group at {}",
                    binding::at(column)
                );
                active = Some(name.clone());
            }
        }
        values.insert((column, Key::Multivoicer), Raw::Multivoicer(active));
        Ok(())
    }

    pub fn display(&self, column: Slot, active: Option<&str>) -> Value {
        if let Some(key) = active {
            json!(self.scope[&column][key].labels)
        } else {
            json!({"VOICING":"Off","MIDI CH":"Off"})
        }
    }

    pub fn adopt(
        &self,
        column: Slot,
        controls: &mut BTreeMap<String, Value>,
        active: Option<&str>,
    ) {
        for group in self.scope[&column].values() {
            for name in group.labels.keys() {
                controls.remove(name);
            }
        }
        if let Some(key) = active {
            controls.extend(self.scope[&column][key].labels.clone());
        }
    }

    pub fn changes(&self, column: Slot, before: &Raw, after: &Raw) -> Result<Vec<Step>> {
        let (key, enable) = match (before, after) {
            (Raw::Multivoicer(None), Raw::Multivoicer(Some(name))) => (name, true),
            (Raw::Multivoicer(Some(name)), Raw::Multivoicer(None)) => (name, false),
            _ => anyhow::bail!(
                "restore the active Multivoicer group before requesting the other selector"
            ),
        };
        let restoration = self
            .scope
            .get(&column)
            .and_then(|m| m.get(key))
            .and_then(|g| g.restore_writes)
            .context("missing verified Multivoicer reversal")?;
        let count = if enable { 1 } else { restoration };
        Ok((0..count)
            .map(|part| {
                Step::Multivoicer(Write {
                    column,
                    key: key.clone(),
                    enable,
                    part,
                })
            })
            .collect())
    }
}

pub(super) struct Write {
    column: Slot,
    key: String,
    enable: bool,
    part: usize,
}

impl Write {
    fn group<'a>(&self, bound: &'a Binding) -> Result<&'a Group> {
        let group = bound
            .coupled
            .scope
            .get(&self.column)
            .and_then(|m| m.get(&self.key))
            .context("missing Multivoicer scope")?;
        ensure!(
            bound.blocks[&self.column].id == MODEL
                && group.restore_writes.is_some_and(|n| self.part < n)
                && (!self.enable || self.part == 0),
            "unapproved Multivoicer operation"
        );
        Ok(group)
    }

    pub fn request(&self, bound: &Binding, id: u64) -> Result<(u16, Vec<u8>)> {
        let group = self.group(bound)?;
        let (index, initial, active) = group.fields[self.part];
        let target = if self.enable { active } else { initial };
        Ok((
            wire::GRID,
            sparse::catalog_scalar(id, self.column.row(), self.column.column(), index, target)?,
        ))
    }

    /// Rebuild every field. For a VOICING trial with retained intervals,
    /// Off can change only the selector. Each remaining write must follow
    /// the precise, individually measured restoration sequence.
    pub fn project(&self, bound: &Binding, bytes: &[u8]) -> Result<Vec<u8>> {
        let group = self.group(bound)?;
        let retained = group.restore_writes == Some(5);
        let mut next = bytes.to_vec();
        for (name, binding) in &bound.coupled.scope[&self.column] {
            for (part, (index, initial, target)) in binding.fields.iter().copied().enumerate() {
                let selected = name == &self.key;
                let from_active = selected && !self.enable && part >= self.part;
                let to_active = selected && (self.enable || (retained && part > self.part));
                let expected = if from_active { target } else { initial };
                let to = if to_active { target } else { initial };
                let (actual, projected) = compare::scalar_at(
                    &next,
                    self.column.row().into(),
                    self.column.column().into(),
                    MODEL,
                    index,
                    to,
                )?;
                ensure!(
                    actual.to_bits() == expected.to_bits(),
                    "changed Multivoicer group at index {index}"
                );
                next = projected;
            }
        }
        ensure!(next != bytes, "redundant Multivoicer edit");
        Ok(next)
    }
}
