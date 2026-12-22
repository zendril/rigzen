//! One addressed, independently verified change on a verified QC chain. No raw
//! transport parameters come from the caller. See docs/qc-chain.md for
//! the published wire reference and the separate firmware evidence gate.
use super::{compare as native, *};
use crate::qc::{
    preset::{Preset, Split},
    source::repository::Trial,
    wire,
};
use serde::Deserialize;

mod exercise;
mod packet;
mod replay;
pub(in crate::qc) mod stereo;
pub(super) use exercise::{exercise, review};
pub(in crate::qc) use replay::Completion;
pub(super) use replay::replay;
pub(super) const FORMAT: &str = "rigzen.qc.structure-verification";
pub(in crate::qc) const GRID_MOVE: u16 = 12;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Debug)]
#[serde(rename_all = "snake_case")]
pub enum StructuralTest {
    Remove,
    Replace,
    Move,
    Transfer,
    Collapse,
    Stereo,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(tag = "operation", rename_all = "snake_case")]
pub(in crate::qc) enum Change {
    Move { from: u8, to: u8, id: u32 },
    // Exchange with an empty cell on the other branch of this same split.
    Transfer { from: u8, to: u8, id: u32 },
    Remove { column: u8, id: u32 },
    Replace { column: u8, before: u32, after: u32 },
}

impl Change {
    pub(in crate::qc) fn target_row(self, row: u8) -> u8 {
        row ^ u8::from(matches!(self, Self::Transfer { .. }))
    }
    pub(in crate::qc) fn kind(self) -> StructuralTest {
        match self {
            Self::Move { .. } => StructuralTest::Move,
            Self::Transfer { .. } => StructuralTest::Transfer,
            Self::Remove { .. } => StructuralTest::Remove,
            Self::Replace { .. } => StructuralTest::Replace,
        }
    }
}

const PAIR: Split = Split { split: 1, mix: 4 };
const NEUTRAL: Split = Split { split: -1, mix: -1 };

// An approved route comes only from a validated binding. The isolated
// split has its own fixed endpoints and may never connect either lane.
pub(in crate::qc) enum Scope<'a> {
    Serial,
    DisconnectedPair,
    Routed {
        ports: [(u32, u32); 4],
        splits: [Option<Split>; 2],
        vacant: &'a [u8],
    },
}

impl Scope<'_> {
    fn checked(&self, bytes: &[u8], row: u8) -> Result<Preset> {
        let p = crate::qc::decode_binary(bytes)?;
        ensure!(
            row < 4
                && p.name.is_empty()
                && p.chains.len() == 4
                && p.chains.iter().all(|lane| lane.models.len() == 8
                    && lane
                        .models
                        .iter()
                        .all(|b| !b.sidechain_source_flag.unwrap_or(false)
                            && !b.sidechain_sink_flag.unwrap_or(false)))
                && p.bypass.len() == 4
                && p.bypass.iter().all(|lane| lane.columns.len() == 8)
                && p.stomp_mode_assignments.is_empty()
                && p.legacy_stomp_mode_stomp_data.is_empty()
                && p.midi_messages
                    .iter()
                    .chain(&p.midi_messages_general)
                    .chain(&p.midi_messages_general_v2)
                    .all(|m| *m == Default::default()),
            "expected an untitled QC working grid without sidechains, footswitches or MIDI"
        );
        let lanes = &p.chains;
        let ports: [_; 4] = std::array::from_fn(|i| (lanes[i].in_portid, lanes[i].out_portid));
        match self {
            Scope::Serial => ensure!(
                matches!(row, 0 | 2)
                    && ports[row as usize] == if row == 0 { (1, 19) } else { (0, 0) }
                    && lanes
                        .iter()
                        .all(|lane| lane.split_control_points.iter().all(|s| s == &NEUTRAL)),
                "unexpected QC structural row routing"
            ),
            Scope::DisconnectedPair | Scope::Routed { .. } => {
                let splits = match self {
                    Scope::DisconnectedPair => {
                        ensure!(
                            matches!(row, 2 | 3)
                                && matches!(ports[0], (0, 0) | (1, 19))
                                && ports[1..] == [(0, 0); 3],
                            "QC structural test pair must remain disconnected"
                        );
                        &[None, Some(PAIR)]
                    }
                    Scope::Routed {
                        ports: expected,
                        splits,
                        ..
                    } => {
                        ensure!(ports == *expected, "unapproved QC structural ports");
                        splits
                    }
                    _ => unreachable!(),
                };
                ensure!(
                    (row.is_multiple_of(2) || splits[usize::from(row / 2)].is_some())
                        && lanes[1].split_control_points.is_empty()
                        && lanes[3].split_control_points.is_empty()
                        && lanes.iter().all(|lane| lane
                            .split_bypass
                            .iter()
                            .chain(&lane.mix_bypass)
                            .all(|f| !f.bypass)),
                    "unexpected QC structural branch or bypass"
                );
                for (i, split) in splits.iter().enumerate() {
                    native::require_split(bytes, 2 * i, split.as_ref().unwrap_or(&NEUTRAL))?;
                }
            }
        }
        Ok(p)
    }
}

fn eligible(p: &Preset, row: u8, col: u8, id: u32) -> Result<()> {
    ensure!(col < 8, "invalid QC change address");
    let r = row as usize;
    let c = col as usize;
    let model = &p.chains[r].models[c];
    let mask = &p.bypass[r].columns[c];
    ensure!(
        model.hash == id
            && model.expression_bypass_info.is_empty()
            && model
                .bypass_expression
                .iter()
                .all(|e| matches!(e.expression, None | Some(0)))
            && model
                .params
                .iter()
                .all(|param| !param.scene_mode && matches!(param.expression, None | Some(0)))
            && !mask.scene_mode.unwrap_or(false)
            && mask.scenes.windows(2).all(|a| a[0] == a[1]),
        "QC structural cell differs or has an assignment"
    );
    if id == 0 {
        ensure!(
            model.params.is_empty()
                && model.bypass_expression.is_empty()
                && matches!(mask.scenes.len(), 0 | 8)
                && mask.scenes.iter().all(|s| !s.bypass),
            "QC destination is not empty"
        );
    } else {
        ensure!(
            !model.params.is_empty()
                && mask.scene_mode == Some(false)
                && mask.scenes.len() == 8
                && !matches!(id,13000..=13008|14000|14001|27000|29001..=29008),
            "unsupported QC structural model or bypass layout"
        );
    }
    Ok(())
}

// Serial and isolated trials leave the opposite primary row unused. Its
// corresponding column supplies an untouched empty-cell template even
// when the active row has eight models.
fn template_row(row: u8) -> u8 {
    if row == 0 { 2 } else { 0 }
}

impl Scope<'_> {
    // Either primary row can be occupied on a linked grid. Use the
    // session's verified original vacancy at the exact affected address.
    fn vacancy<'a>(
        &'a self,
        before: &'a [u8],
        p: &Preset,
        row: u8,
        col: u8,
    ) -> Result<(&'a [u8], &'a [u8])> {
        if let Self::Routed { vacant, .. } = self {
            let blank = Scope::Serial.checked(vacant, 2)?;
            eligible(&blank, row, col, 0)?;
            native::cell_at(vacant, row.into(), col.into())
        } else {
            let other = template_row(row);
            eligible(p, other, col, 0)?;
            native::cell_at(before, other.into(), col.into())
        }
    }
    fn prior(&self, row: u8, change: Change, before: &[u8]) -> Result<Preset> {
        let p = self.checked(before, row)?;
        let (source, model) = match change {
            Change::Move { from, to, id } => {
                ensure!(from != to, "choose distinct QC cells");
                eligible(&p, row, to, 0)?;
                (from, id)
            }
            Change::Transfer { from, to, id } => {
                let points = match self {
                    Self::Serial => None,
                    Self::DisconnectedPair => Some(&PAIR),
                    Self::Routed { splits, .. } => splits[usize::from(row / 2)].as_ref(),
                }
                .context("a QC transfer needs an existing split")?;
                ensure!(
                    [from, to]
                        .iter()
                        .all(|c| (points.split..=points.mix).contains(&i32::from(*c))),
                    "keep the QC transfer inside one split"
                );
                eligible(&p, row ^ 1, to, 0)?;
                (from, id)
            }
            Change::Remove { column, id } => {
                self.vacancy(before, &p, row, column)?;
                (column, id)
            }
            Change::Replace {
                column,
                before,
                after,
            } => {
                ensure!(
                    after != 0
                        && before != after
                        && !matches!(after,13000..=13008|14000|14001|27000|29001..=29008),
                    "choose a different standard QC model"
                );
                (column, before)
            }
        };
        ensure!(model != 0, "expected a populated QC cell");
        eligible(&p, row, source, model)?;
        Ok(p)
    }

    pub(in crate::qc) fn request(
        &self,
        id: u64,
        row: u8,
        change: Change,
        before: &[u8],
    ) -> Result<(u16, Vec<u8>)> {
        ensure!(id != 0, "invalid QC structural request");
        let p = self.prior(row, change, before)?;
        let (command, body) = packet::encode(id, row, change, &p);
        wire::check_report(command, &body)?;
        Ok((command, body))
    }

    pub(in crate::qc) fn compare(
        &self,
        row: u8,
        change: Change,
        before: &[u8],
        after: &[u8],
        replacement: Option<&Trial>,
    ) -> Result<()> {
        let previous = self.prior(row, change, before)?;
        let p = self.checked(after, row)?;
        let r = row as usize;
        ensure!(
            replacement.is_some() == matches!(change, Change::Replace { .. }),
            "QC replacement trial mismatch"
        );
        match change {
            Change::Move { from, to, id } | Change::Transfer { from, to, id } => {
                let dest = change.target_row(row);
                eligible(&p, row, from, 0)?;
                eligible(&p, dest, to, id)?;
                let (d, a, b) = (usize::from(dest), from as usize, to as usize);
                native::unchanged_except_cells(before, after, &[(r, a), (d, b)])?;
                ensure!(
                    native::cell_at(before, r, a)? == native::cell_at(after, d, b)?
                        && native::cell_at(before, d, b)? == native::cell_at(after, r, a)?,
                    "QC move changed the model, empty cell or bypass state"
                );
            }
            Change::Remove { column, .. } => {
                eligible(&p, row, column, 0)?;
                let c = column as usize;
                native::unchanged_outside_cells(before, after, r, &[c])?;
                let (model, bypass) = native::cell_at(after, r, c)?;
                ensure!(
                    self.vacancy(before, &previous, row, column)? == (model, bypass),
                    "QC removal differs from the untouched vacant cell and bypass template"
                );
                ensure!(
                    p.chains[r].models[c].encode_to_vec() == model
                        && p.bypass[r].columns[c].encode_to_vec() == bypass,
                    "QC removal left unrecognized cell fields"
                );
            }
            Change::Replace {
                column, after: id, ..
            } => {
                eligible(&p, row, column, id)?;
                let c = column as usize;
                native::unchanged_outside_cells(before, after, r, &[c])?;
                let trial = replacement.context("missing QC replacement trial")?;
                ensure!(
                    trial.id == id
                        && trial.assets.is_empty()
                        && p.chains[r].models[c].params.len() == trial.count + 1,
                    "unexpected QC replacement model or parameter count"
                );
            }
        }
        Ok(())
    }
}

pub(in crate::qc) fn request(
    id: u64,
    row: u8,
    change: Change,
    before: &[u8],
) -> Result<(u16, Vec<u8>)> {
    Scope::Serial.request(id, row, change, before)
}
pub(in crate::qc) fn compare(
    row: u8,
    change: Change,
    before: &[u8],
    after: &[u8],
    replacement: Option<&Trial>,
) -> Result<()> {
    Scope::Serial.compare(row, change, before, after, replacement)
}
