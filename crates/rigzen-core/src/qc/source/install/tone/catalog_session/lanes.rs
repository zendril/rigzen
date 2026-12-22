//! A mixer is a lane component with its own sparse address. Its observed
//! shared values become the defaults when a split is first added.
use super::*;
use crate::qc::source::install::tone::short_number;
use crate::qc::{
    catalog,
    models::{self, Role},
};

pub(super) fn id() -> u32 {
    models::lane(Role::Mixer)
}

pub(super) fn controls() -> impl Iterator<Item = (usize, String)> {
    models::fields(id())
        .into_iter()
        .flatten()
        .enumerate()
        .filter(|(_, c)| c.build && c.condition.is_none() && c.range().is_some())
        .map(|(index, _)| (index, setting_key(id(), index)))
}

fn scene_allowed(index: usize) -> bool {
    models::model(id())
        .and_then(|m| m.readback.as_ref())
        .is_some_and(|e| e.assign.contains(&index) && e.scene.contains(&index))
}

pub(in crate::qc) fn scope() -> Value {
    json!({"at":"R3.mixer","requires":"linked_parallel",
        "locations":[{"at":"R1.mixer","requires":"parallel_r1"},{"at":"R3.mixer","requires":"parallel"}],
        "numeric_keys":controls().map(|(_,k)|k).collect::<Vec<_>>(),
        "scene_numeric_keys":controls().filter(|(i,_)|scene_allowed(*i)).map(|(_,k)|k).collect::<Vec<_>>(),
        "defaults":"observed when the split is added","device_write_allowed":false})
}

pub(super) fn index(key: &str) -> Result<usize> {
    controls()
        .find(|(_, k)| k == key)
        .map(|(i, _)| i)
        .with_context(|| format!("unsupported shared QC mixer key {key}"))
}

pub(super) fn display(key: &str, bits: u32) -> Value {
    let Some(scale) = index(key).ok().and_then(|i| catalog::range(id(), i)) else {
        return Value::Null;
    };
    scale
        .display(f64::from(f32::from_bits(bits)))
        .map_or(Value::Null, |x| short_number(scale, x))
}

pub(super) fn bind(
    draft: &Draft,
    catalog: &Catalog,
    assignments: &mut Vec<scenes::Assignment>,
) -> Result<Settings> {
    ensure!(
        draft
            .doc
            .lanes
            .keys()
            .all(|k| matches!(k.as_str(), "R1.mixer" | "R3.mixer" | stereo::AT)),
        "unsupported connected QC lane"
    );
    let mut requested = Settings::new();
    if !draft.doc.routed() {
        return Ok(requested);
    }
    catalog.check_linked_declarations(draft.doc.splits().next().is_some())?;
    stereo::bind(draft, catalog, &mut requested)?;
    for (r, _) in draft.doc.splits() {
        let slot = Slot::mixer(r);
        if let Some(overrides) = draft.doc.lanes.get(&binding::at(slot)) {
            bind_mixer(slot, overrides, &mut requested, assignments)?;
        }
    }
    Ok(requested)
}

fn bind_mixer(
    slot: Slot,
    overrides: &BTreeMap<String, Value>,
    requested: &mut Settings,
    assignments: &mut Vec<scenes::Assignment>,
) -> Result<()> {
    for (key, value) in overrides {
        let i = index(key)?;
        let scale = catalog::range(id(), i).context("unreviewed QC mixer scale")?;
        let encode = |v: &Value| -> Result<Raw> {
            let position = v
                .as_f64()
                .filter(|x| scale.accepts(*x, scale.unit))
                .and_then(|x| scale.normalize(x))
                .context("invalid QC mixer value")?;
            Ok(Raw::Number((position as f32).to_bits()))
        };
        if let Some(table) = value.as_object() {
            ensure!(scene_allowed(i), "QC mixer {key} needs shared scope");
            let mut values = BTreeMap::new();
            for (scene, v) in table {
                values.insert(scene.parse()?, encode(v)?);
            }
            assignments.push(scenes::Assignment {
                column: slot,
                control: Some(key.clone()),
                values,
            });
        } else {
            requested.insert((slot, Key::Numeric(key.clone(), None)), encode(value)?);
        }
    }
    Ok(())
}

impl Binding {
    pub(super) fn model(&self, slot: Slot) -> u32 {
        if slot == Slot::STEREO {
            stereo::ID
        } else if slot.is_mixer() {
            id()
        } else {
            self.blocks[&slot].id
        }
    }

    pub(super) fn parameter(&self, slot: Slot, key: &str) -> Result<usize> {
        if slot.is_mixer() {
            index(key)
        } else {
            Ok(self.controls[&slot].numeric[key].index)
        }
    }

    pub(super) fn read_mixer(
        &self,
        slot: Slot,
        bytes: &[u8],
        insertion: bool,
        values: &mut Settings,
    ) -> Result<()> {
        for (i, key) in controls() {
            let address = (slot, Key::Numeric(key, None));
            if !insertion && self.assigned(&address) {
                continue;
            }
            let table = compare::mixer_table(bytes, slot.row(), id(), i, false)?;
            values.insert(address, Raw::Number(table.values[0].to_bits()));
        }
        Ok(())
    }
}

pub(super) fn project(
    grid: &[u8],
    slot: Slot,
    key: &str,
    scene: Option<char>,
    bits: u32,
) -> Result<Vec<u8>> {
    let table = compare::mixer_table(grid, slot.row(), id(), index(key)?, scene.is_some())?;
    let selected = scene.map(scenes::index).transpose()?;
    let mut changed = grid.to_vec();
    for (i, leaf) in table.leaves.into_iter().enumerate() {
        if selected.is_none_or(|s| s == i) {
            changed[leaf].copy_from_slice(&bits.to_le_bytes());
        }
    }
    ensure!(changed != grid, "redundant QC mixer edit");
    Ok(changed)
}
