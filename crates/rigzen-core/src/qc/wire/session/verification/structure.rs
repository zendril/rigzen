//! One addressed, same-row change on a simple serial QC chain. No raw
//! transport parameters come from the caller. See docs/qc-chain.md for
//! the published wire reference and the separate firmware evidence gate.
use super::{compare as native, *};
use crate::qc::{preset::Preset, source::repository::Trial, wire};
use serde::Deserialize;

mod exercise;
mod packet;
mod replay;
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
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(tag = "operation", rename_all = "snake_case")]
pub(in crate::qc) enum Change {
    Move { from: u8, to: u8, id: u32 },
    Remove { column: u8, id: u32 },
    Replace { column: u8, before: u32, after: u32 },
}

impl Change {
    pub(in crate::qc) fn kind(self) -> StructuralTest {
        match self {
            Self::Move { .. } => StructuralTest::Move,
            Self::Remove { .. } => StructuralTest::Remove,
            Self::Replace { .. } => StructuralTest::Replace,
        }
    }
}

fn checked(bytes: &[u8], row: u8) -> Result<Preset> {
    let p = crate::qc::decode_binary(bytes)?;
    ensure!(
        matches!(row, 0 | 2)
            && p.name.is_empty()
            && p.chains.len() == 4
            && p.chains.iter().all(|lane| lane.models.len() == 8
                && lane
                    .split_control_points
                    .iter()
                    .all(|s| s.split == -1 && s.mix == -1)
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
        "expected an untitled QC serial working grid without splits, sidechains, footswitches or MIDI"
    );
    let lane = &p.chains[row as usize];
    ensure!(
        (lane.in_portid, lane.out_portid) == if row == 0 { (1, 19) } else { (0, 0) },
        "unexpected QC structural row routing"
    );
    Ok(p)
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

// Both supported modes leave the opposite primary row unused. Its
// corresponding column supplies an untouched empty-cell template even
// when the active row has eight models.
fn template_row(row: u8) -> u8 {
    if row == 0 { 2 } else { 0 }
}

fn prior(row: u8, change: Change, before: &[u8]) -> Result<Preset> {
    let p = checked(before, row)?;
    let (source, model) = match change {
        Change::Move { from, to, id } => {
            ensure!(from != to, "choose distinct QC cells");
            eligible(&p, row, to, 0)?;
            (from, id)
        }
        Change::Remove { column, id } => {
            eligible(&p, template_row(row), column, 0)?;
            native::cell_at(before, template_row(row).into(), column.into())?;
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
    id: u64,
    row: u8,
    change: Change,
    before: &[u8],
) -> Result<(u16, Vec<u8>)> {
    ensure!(id != 0, "invalid QC structural request");
    let p = prior(row, change, before)?;
    let (command, body) = packet::encode(id, row, change, &p);
    wire::check_report(command, &body)?;
    Ok((command, body))
}

pub(in crate::qc) fn compare(
    row: u8,
    change: Change,
    before: &[u8],
    after: &[u8],
    replacement: Option<&Trial>,
) -> Result<()> {
    prior(row, change, before)?;
    let p = checked(after, row)?;
    let r = row as usize;
    ensure!(
        replacement.is_some() == matches!(change, Change::Replace { .. }),
        "QC replacement trial mismatch"
    );
    match change {
        Change::Move { from, to, id } => {
            eligible(&p, row, from, 0)?;
            eligible(&p, row, to, id)?;
            let (a, b) = (from as usize, to as usize);
            native::unchanged_outside_cells(before, after, r, &[a, b])?;
            ensure!(
                native::cell_at(before, r, a)? == native::cell_at(after, r, b)?
                    && native::cell_at(before, r, b)? == native::cell_at(after, r, a)?,
                "QC move changed the model, empty cell or bypass state"
            );
        }
        Change::Remove { column, .. } => {
            eligible(&p, row, column, 0)?;
            let c = column as usize;
            native::unchanged_outside_cells(before, after, r, &[c])?;
            let (model, bypass) = native::cell_at(after, r, c)?;
            ensure!(
                native::cell_at(before, template_row(row).into(), c)? == (model, bypass),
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
