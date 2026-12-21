//! Placement uses only the reviewed full-size QC port pairs. Move a split
//! only from its verified previous endpoints on that same pair of rows.
use super::*;
use crate::qc::{
    decode_binary,
    preset::{Preset, Split},
    source::{
        Row,
        install::{StudyLayout, compute, paths},
    },
};

impl Step {
    pub(super) fn route(action: Action, prior: Option<&Binding>) -> Self {
        let previous = match &action {
            Action::Split { row, .. } => Some(previous_points(prior, *row)),
            _ => None,
        };
        Self::Route(action, previous)
    }
}

fn previous_points(prior: Option<&Binding>, row: u8) -> Split {
    prior
        .and_then(|b| b.draft.doc.split_at(row))
        .map_or(Split { split: -1, mix: -1 }, |p| p.points())
}

pub(super) fn compare_action(
    action: &Action,
    previous: Option<&Split>,
    old: &[u8],
    new: &[u8],
) -> Result<()> {
    match action {
        Action::Ports { row, input, output } => {
            compare::route(old, new, usize::from(*row), Some((*input, *output)), None)
        }
        Action::Split { row, points } => compare::route(
            old,
            new,
            usize::from(*row),
            None,
            Some((previous.context("missing QC split baseline")?, points)),
        ),
        _ => anyhow::bail!("unexpected QC routing operation"),
    }
}

/// Check the registered lane models independently of the catalog cells.
/// Dynamic controls in a grid block cannot be interpreted as lane data.
fn centered(grid: &mut Preset, row: usize) -> Result<()> {
    let mut lane = std::mem::take(&mut grid.chains[row]);
    lane.models.iter_mut().for_each(|m| *m = Default::default());
    let upper = Row::read(lane, std::mem::take(&mut grid.bypass[row]))?;
    ensure!(
        upper.mix_bypass == [false; 8]
            && upper.split_bypass == [false; 8]
            && SCENES.into_iter().all(|s| paths::check_balance(&upper, s)),
        "parallel routing requires a centered, normal QC splitter and an enabled row {} mixer",
        row + 1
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

// Full-size 4.1.0 blanks can set the preset follow bit with no active
// sidechain. In that layout we require explicit negative flags at all
// 32 cells and all four inputs. The route comparison retains the bit.
fn no_active_sidechains(grid: &Preset) -> bool {
    let explicit = grid.side_chain_follow_exists == Some(true);
    grid.chains.iter().all(|lane| {
        let complete = !explicit
            || (matches!(lane.input_control.as_slice(), [input]
                if input.sidechain_source_flag == Some(false))
                && lane.models.iter().all(|cell| {
                    cell.sidechain_source_flag == Some(false)
                        && cell.sidechain_sink_flag == Some(false)
                }));
        complete
            && lane
                .models
                .iter()
                .chain(&lane.input_control)
                .chain(&lane.output_control)
                .chain(&lane.splitter)
                .chain(&lane.combined_splitter)
                .chain(&lane.mixer)
                .all(|block| {
                    block.sidechain_sink_flag != Some(true)
                        && block.sidechain_source_flag != Some(true)
                })
    })
}

impl Binding {
    pub(super) fn structure_scope<'a>(
        &self,
        vacant: &'a [u8],
    ) -> wire::catalog_structure::Scope<'a> {
        let doc = &self.draft.doc;
        if doc.routed() {
            wire::catalog_structure::Scope::Routed {
                ports: doc.layout().ports(),
                splits: [0, 2].map(|row| doc.split_at(row).map(|p| p.points())),
                vacant,
            }
        } else {
            wire::catalog_structure::Scope::Serial
        }
    }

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
        if doc.routed() {
            let chains = &source.chains;
            ensure!(
                no_active_sidechains(&source),
                "cannot change routing around active QC sidechains"
            );
            ensure!(
                chains[1].split_control_points.is_empty()
                    && chains[3].split_control_points.is_empty()
                    && chains.iter().all(|r| r
                        .split_bypass
                        .iter()
                        .chain(&r.mix_bypass)
                        .all(|f| !f.bypass)),
                "unexpected QC split, merge or bypass"
            );
            for row in [0, 2] {
                let index = usize::from(row);
                let old = previous.and_then(|p| p.split_at(row));
                let requested = doc.split_at(row);
                compare::require_split(bytes, index, &previous_points(prior, row))?;
                if old == requested {
                    continue;
                }
                let points = requested
                    .context("keep both branches of each QC split")?
                    .points();
                if old.is_none() {
                    self.read_mixer(Slot::mixer(row), bytes, true, &mut Settings::new())?;
                }
                centered(&mut source, index)?;
                steps.push(Action::Split { row, points });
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
        let points = [0, 2].map(|row| self.draft.doc.split_at(row).map(|p| p.points()));
        compute::ordered_insertions(points.each_ref().map(Option::as_ref), cells)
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
        self.branch_masks(bytes, allow_new, None)
    }

    pub(super) fn check_surviving_branches(&self, bytes: &[u8], omit: Option<Slot>) -> Result<()> {
        self.branch_masks(bytes, false, omit)
    }

    fn branch_masks(&self, bytes: &[u8], allow_new: bool, omit: Option<Slot>) -> Result<()> {
        if let Some((row, scene)) = self.inactive_branches(bytes, allow_new, omit)?.first() {
            anyhow::bail!(
                "QC row {} has no active parallel block in scene {scene}",
                row + 1
            );
        }
        Ok(())
    }

    pub(super) fn inactive_branches(
        &self,
        bytes: &[u8],
        allow_new: bool,
        omit: Option<Slot>,
    ) -> Result<Vec<(u8, char)>> {
        let mut inactive = vec![];
        if self.draft.doc.splits().next().is_none() {
            return Ok(inactive);
        }
        let g = grid(bytes)?;
        for (upper, p) in self.draft.doc.splits() {
            if !allow_new {
                compare::require_split(bytes, usize::from(upper), &p.points())?;
            }
            for (s, scene) in SCENES.into_iter().enumerate() {
                for row in [upper, upper + 1] {
                    let mut active = false;
                    for column in p.split - 1..p.merge {
                        let slot = Slot::cell(row, column);
                        if Some(slot) == omit {
                            continue;
                        }
                        let Some(trial) = self.blocks.get(&slot) else {
                            continue;
                        };
                        let model = &g.chains[usize::from(row)].models[usize::from(column)];
                        if allow_new && model.hash == 0 {
                            active |= !self.draft.doc.blocks[&binding::at(slot)]
                                .bypass
                                .as_ref()
                                .and_then(|v| {
                                    v.as_bool().or_else(|| v[scene.to_string()].as_bool())
                                })
                                .unwrap_or(self.controls[&slot].inserted_bypassed);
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
                    if !active {
                        inactive.push((row, scene));
                    }
                }
            }
        }
        Ok(inactive)
    }
}
