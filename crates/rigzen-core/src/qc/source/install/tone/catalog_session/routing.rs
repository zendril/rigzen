//! Placement uses only the reviewed full-size QC port pairs. Route edits
//! can add a link or a neutral split. Never infer or move a pre-existing one.
use super::*;
use crate::qc::{
    decode_binary,
    preset::{Preset, Split},
    source::{
        Row,
        install::{StudyLayout, compute, paths},
    },
};

pub(super) fn compare_action(action: &Action, old: &[u8], new: &[u8]) -> Result<()> {
    match action {
        Action::Ports { row, input, output } => {
            compare::route(old, new, usize::from(*row), Some((*input, *output)), None)
        }
        Action::Split { row: 2, points } => compare::route(old, new, 2, None, Some(points)),
        _ => anyhow::bail!("unexpected QC routing operation"),
    }
}

/// Check the registered lane models independently of the catalog cells.
/// Dynamic controls in a grid block cannot be interpreted as lane data.
fn centered(grid: &mut Preset) -> Result<()> {
    let mut lane = std::mem::take(&mut grid.chains[2]);
    lane.models.iter_mut().for_each(|m| *m = Default::default());
    let upper = Row::read(lane, std::mem::take(&mut grid.bypass[2]))?;
    ensure!(
        upper.mix_bypass == [false; 8]
            && upper.split_bypass == [false; 8]
            && SCENES.into_iter().all(|s| paths::check_balance(&upper, s)),
        "parallel routing requires a centered, normal QC splitter and an enabled row 3 mixer"
    );
    Ok(())
}

fn grid(bytes: &[u8]) -> Result<Preset> {
    let grid = decode_binary(bytes)?;
    ensure!(
        grid.chains.len() == 4
            && grid.bypass.len() == 4
            && grid.chains.iter().all(|r| r.models.len() == 8)
            && grid.bypass.iter().all(|r| r.columns.len() == 8),
        "incomplete QC grid"
    );
    Ok(grid)
}

fn ports(grid: &Preset) -> [(u32, u32); 4] {
    std::array::from_fn(|i| (grid.chains[i].in_portid, grid.chains[i].out_portid))
}

fn neutral(points: &[Split]) -> bool {
    matches!(points,[point] if point.split == -1 && point.mix == -1)
}

impl Binding {
    pub(super) fn routes(&self, bytes: &[u8], prior: Option<&Binding>) -> Result<Vec<Action>> {
        let mut source = grid(bytes)?;
        let before = ports(&source);
        let previous = prior.map(|p| &p.draft.doc);
        if let Some(old) = previous {
            ensure!(before == old.layout().ports(), "unreviewed QC route change");
        } else {
            ensure!(
                before == StudyLayout::SingleRow.ports() || before == [(0, 0); 4],
                "expected a neutral QC starting route"
            );
        }
        let doc = &self.draft.doc;
        let mut steps = compute::connect_ports(before, doc.layout().ports())?;
        if doc.linked() {
            let chains = &source.chains;
            ensure!(
                neutral(&chains[0].split_control_points)
                    && chains[1].split_control_points.is_empty()
                    && chains[3].split_control_points.is_empty()
                    && chains.iter().all(|r| r
                        .split_bypass
                        .iter()
                        .chain(&r.mix_bypass)
                        .all(|f| !f.bypass)),
                "unexpected QC split, merge or bypass"
            );
            let current = &chains[2].split_control_points;
            match (previous.and_then(|p| p.parallel), doc.parallel) {
                (None, Some(p)) => {
                    steps.push(compute::connect_split(current, &p.points())?);
                    self.read_mixer(bytes, true, &mut Settings::new())?;
                    centered(&mut source)?;
                }
                (None, None) => ensure!(neutral(current), "expected a neutral row 3 split"),
                (Some(old), Some(new)) if old == new => {
                    ensure!(current.as_slice() == [old.points()], "QC split changed")
                }
                _ => anyhow::bail!("keep the existing QC split and merge"),
            }
        }
        for action in &steps {
            action.request(u64::MAX, 'A')?;
        }
        Ok(steps)
    }

    pub(super) fn insertions(&self, prior: Option<&Binding>) -> Vec<Slot> {
        let cells = self
            .blocks
            .iter()
            .filter(|(slot, _)| prior.is_none_or(|p| !p.blocks.contains_key(slot)))
            .map(|(slot, t)| (slot.row(), slot.column(), t.id))
            .collect();
        let split = self.draft.doc.parallel.map(|p| p.points());
        compute::ordered_insertions(split.as_ref(), cells)
            .into_iter()
            .map(|action| match action {
                Action::Insert { row, column, .. } => Slot::cell(row, column),
                _ => unreachable!(),
            })
            .collect()
    }

    /// Check the resulting native bypass masks, including any manual
    /// changes and insertion defaults omitted from the musical definition.
    pub(super) fn check_branches(&self, bytes: &[u8], allow_new: bool) -> Result<()> {
        let Some(p) = self.draft.doc.parallel else {
            return Ok(());
        };
        let g = grid(bytes)?;
        for (s, scene) in SCENES.into_iter().enumerate() {
            for row in [2, 3] {
                let mut active = false;
                for column in p.split - 1..p.merge {
                    let slot = Slot::cell(row, column);
                    let Some(trial) = self.blocks.get(&slot) else {
                        continue;
                    };
                    let model = &g.chains[usize::from(row)].models[usize::from(column)];
                    if allow_new && model.hash == 0 {
                        active |= self.draft.doc.blocks[&binding::at(slot)]
                            .bypass
                            .as_ref()
                            .and_then(|v| v.as_bool().or_else(|| v[scene.to_string()].as_bool()))
                            != Some(true);
                        continue;
                    }
                    let mask = &g.bypass[usize::from(row)].columns[usize::from(column)];
                    ensure!(
                        model.hash == trial.id
                            && !model.sidechain_source_flag.unwrap_or(false)
                            && !model.sidechain_sink_flag.unwrap_or(false)
                            && mask.scenes.len() == 8
                            && mask.scene_mode.is_some(),
                        "unverified QC parallel block or bypass at {}",
                        binding::at(slot)
                    );
                    active |= !mask.scenes[s].bypass;
                }
                ensure!(
                    active,
                    "QC row {} has no active parallel block in scene {scene}",
                    row + 1
                );
            }
        }
        Ok(())
    }
}
