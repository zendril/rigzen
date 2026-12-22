//! One fixed selector on a matching pair of rows. The disconnected
//! proof and separately approved working revision share one encoder,
//! mirror comparison and guard on the two active test blocks.
use super::*;
use crate::qc::preset::{Block, ParamValue};
use std::ops::Range;

const ROW: usize = 2;
const COLUMN: usize = exercise::AT as usize;
pub(in crate::qc) const MODEL: u32 = exercise::SOURCE;
pub(in crate::qc) const SPAN: (u8, u8) = ((PAIR.split + 1) as u8, (PAIR.mix + 1) as u8);
pub(in crate::qc) const CELLS: [&str; 2] = ["R3C3", "R4C3"];

fn shared(model: &Block, index: usize, value: f32) -> Result<()> {
    let p = model
        .params
        .get(index)
        .context("missing QC splitter control")?;
    ensure!(
        p.param_values.len() == 8
            && p.param_values
                .iter()
                .all(|v| v.normalized().is_ok_and(|n| n.to_bits() == value.to_bits())),
        "unverified QC splitter control or companion value"
    );
    Ok(())
}

fn lane(data: &[u8], expected: bool) -> Result<Vec<Range<usize>>> {
    let grid = crate::qc::decode_binary(data)?;
    let r = grid.chains.get(ROW).context("missing QC third lane")?;
    let ([simple], [combined], [mixer]) = (
        r.splitter.as_slice(),
        r.combined_splitter.as_slice(),
        r.mixer.as_slice(),
    ) else {
        anyhow::bail!("expected one simple and one combined QC splitter and one mixer");
    };
    ensure!(
        (simple.hash, combined.hash, mixer.hash) == (10002, 10004, 11000)
            && (
                simple.params.len(),
                combined.params.len(),
                mixer.params.len()
            ) == (3, 8, 8)
            && r.split_bypass.len() == 8
            && r.mix_bypass.len() == 8
            && r.split_bypass
                .iter()
                .chain(&r.mix_bypass)
                .all(|s| !s.bypass)
            && [simple, combined, mixer]
                .iter()
                .all(|m| m.expression_bypass_info.is_empty()
                    && m.bypass_expression
                        .iter()
                        .all(|e| matches!(e.expression, None | Some(0)))
                    && m.params
                        .iter()
                        .all(|p| !p.scene_mode && matches!(p.expression, None | Some(0))))
            && grid.chains.iter().all(|r| r
                .input_control
                .iter()
                .chain(&r.output_control)
                .chain(&r.mixer)
                .chain(&r.splitter)
                .chain(&r.combined_splitter)
                .all(|m| m.sidechain_sink_flag != Some(true)
                    && m.sidechain_source_flag != Some(true))),
        "stereo trial requires unassigned active QC splitters and mixer without sidechains"
    );
    shared(simple, 0, 0.5)?;
    shared(simple, 1, f32::from(expected))?;
    shared(combined, 0, 0.)?;
    shared(combined, 1, f32::from(expected))?;
    shared(combined, 2, 0.5)?;
    shared(combined, 6, 0.)?;
    shared(mixer, 6, 0.)?;
    let tables = native::stereo_tables(data)?;
    ensure!(
        tables
            .iter()
            .all(|table| table.values[0].to_bits() == f32::from(expected).to_bits()),
        "wrong or inconsistent QC stereo baseline"
    );
    Ok(tables.into_iter().flat_map(|table| table.leaves).collect())
}

pub(super) fn preflight(plan: &VerificationPlan) -> Result<()> {
    crate::qc::Catalog::from_target(plan.source.target_data().1)?
        .check_linked_declarations(true)?;
    normal(plan.source.working_grid())
}

pub(in crate::qc) fn normal(data: &[u8]) -> Result<()> {
    lane(data, false)?;
    Ok(())
}

fn active_pair(p: &Preset) -> Result<()> {
    for row in [ROW, ROW + 1] {
        eligible(p, row as u8, COLUMN as u8, MODEL)?;
        ensure!(
            p.bypass[row].columns[COLUMN]
                .scenes
                .iter()
                .all(|s| !s.bypass)
                && p.chains[row]
                    .models
                    .iter()
                    .enumerate()
                    .all(|(c, m)| c == COLUMN || m.hash == 0),
            "stereo requires the two active trial blocks on the QC split"
        );
    }
    Ok(())
}

fn projection(data: &[u8], split: bool) -> Result<Vec<u8>> {
    let p = Scope::DisconnectedPair.checked(data, ROW as u8)?;
    active_pair(&p)?;
    mirror(data, split)
}

fn mirror(data: &[u8], split: bool) -> Result<Vec<u8>> {
    let mut changed = data.to_vec();
    for leaf in lane(data, !split)? {
        changed[leaf].copy_from_slice(&f32::from(split).to_le_bytes());
    }
    lane(&changed, split)?;
    Ok(changed)
}

/// A working revision needs its own authorized route. The disconnected
/// scope cannot supply this readback or be used to construct a revision.
pub(in crate::qc) fn working_state(scope: Scope<'_>, data: &[u8]) -> Result<bool> {
    ensure!(
        matches!(&scope, Scope::Routed { splits: [None, Some(points)], .. } if points == &PAIR),
        "expected the verified QC row 3 stereo split"
    );
    let p = scope.checked(data, ROW as u8)?;
    active_pair(&p)?;
    let split = native::stereo_tables(data)?[0].values[0] == 1.;
    lane(data, split)?;
    Ok(split)
}

pub(in crate::qc) fn working_projection(
    scope: Scope<'_>,
    data: &[u8],
    split: bool,
) -> Result<Vec<u8>> {
    ensure!(
        working_state(scope, data)? != split,
        "redundant QC stereo change"
    );
    mirror(data, split)
}

/// Shared by the live trial and replay. Both selector tables have to
/// change together. No allowance for DSP or companion drift on this step.
pub(super) fn verify(old: &[u8], new: &[u8], split: bool) -> Result<()> {
    ensure!(
        projection(old, split)? == new,
        "QC stereo readback differs from the two exact mirrored selector tables"
    );
    Ok(())
}

// Fixed field numbers. The only variable payloads are the correlation ID
// and one of the two declared endpoint values. No caller supplies an address.
#[derive(Message)]
struct Update {
    #[prost(uint32, required, tag = "1")]
    action: u32,
    #[prost(uint64, required, tag = "2")]
    id: u64,
    #[prost(message, required, tag = "3")]
    preset: Body,
}
#[derive(Message)]
struct Body {
    #[prost(message, required, tag = "11")]
    lane: Lane,
}
#[derive(Message)]
struct Lane {
    #[prost(message, required, tag = "12")]
    combined: Control,
    #[prost(uint32, required, tag = "14")]
    row: u32,
}
#[derive(Message)]
struct Control {
    #[prost(message, required, tag = "2")]
    parameter: Selector,
    #[prost(uint32, required, tag = "5")]
    column: u32,
}
#[derive(Message)]
struct Selector {
    #[prost(message, required, tag = "5")]
    value: ParamValue,
    #[prost(uint32, required, tag = "6")]
    index: u32,
}

pub(super) fn packet(id: u64, grid: &[u8], split: bool) -> Result<(u16, Vec<u8>)> {
    projection(grid, split)?;
    encode(id, split)
}

pub(in crate::qc) fn encode(id: u64, split: bool) -> Result<(u16, Vec<u8>)> {
    ensure!(id > 0, "missing QC stereo request ID");
    let update = Update {
        action: 1,
        id,
        preset: Body {
            lane: Lane {
                row: 2,
                combined: Control {
                    column: 0,
                    parameter: Selector {
                        index: 1,
                        value: ParamValue::from_float(f32::from(split)),
                    },
                },
            },
        },
    };
    let bytes = wire::check_grid_report(&update.encode_to_vec())?;
    ensure!(
        Update::decode(bytes.as_slice())?.encode_to_vec() == bytes,
        "unexpected QC stereo probe packet"
    );
    Ok((wire::GRID, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::qc::preset::{Flag, Param};

    fn model(hash: u32, values: &[f32]) -> Block {
        Block {
            hash,
            params: values
                .iter()
                .map(|&x| Param {
                    expression: Some(0),
                    expression_min: Some(0.),
                    expression_max: Some(1.),
                    param_values: vec![ParamValue::from_float(x); 8],
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    fn active_pair() -> Preset {
        let mut grid = rehearse::blank();
        let flags = || vec![Flag { bypass: false }; 8];
        grid.chains[0].split_control_points = vec![NEUTRAL];
        let row = &mut grid.chains[2];
        row.split_control_points = vec![PAIR];
        row.split_bypass = flags();
        row.mix_bypass = flags();
        row.splitter = vec![model(10002, &[0.5, 0., 0.])];
        row.combined_splitter = vec![model(10004, &[0., 0., 0.5, 0.5, 0.5, 0.5, 0., 0.])];
        row.mixer = vec![model(11000, &[0.5, 0.5, 0.5, 0.5, 0., 0.5, 0., 0.])];
        for i in [2, 3] {
            grid.chains[i].models[2] = model(10, &[0.2, 0.3, 0.4, 0.]);
            grid.bypass[i].columns[2].scene_mode = Some(false);
            grid.bypass[i].columns[2].scenes = flags();
        }
        grid
    }

    fn set_pair(grid: &mut Preset, value: f32) {
        let row = &mut grid.chains[2];
        for model in [&mut row.splitter[0], &mut row.combined_splitter[0]] {
            model.params[1]
                .param_values
                .fill(ParamValue::from_float(value));
        }
    }

    #[test]
    fn stereo_probe_pins_the_combined_lane_address_and_exact_involution() -> Result<()> {
        let mut grid = active_pair();
        let initial = grid.encode_to_vec();
        let mut expected = vec![
            8, 1, 16, 7, 26, 19, 90, 17, 98, 13, 18, 9, 42, 5, 21, 0, 0, 128, 63, 48, 1, 40, 0,
            112, 2,
        ];
        assert_eq!(packet(7, &initial, true)?, (wire::GRID, expected.clone()));
        assert!(packet(7, &initial, false).is_err());
        assert!(packet(0, &initial, true).is_err());
        set_pair(&mut grid, 1.);
        let split = grid.encode_to_vec();
        verify(&initial, &split, true)?;
        expected[17..19].fill(0);
        assert_eq!(packet(7, &split, false)?, (wire::GRID, expected));
        verify(&split, &initial, false)?;
        assert!(packet(7, &split, true).is_err());
        let mut changed = Preset::decode(initial.as_slice())?;
        changed.chains[2].out_portid = 19;
        assert!(packet(7, &changed.encode_to_vec(), true).is_err());
        Ok(())
    }

    #[test]
    fn stereo_requires_two_complete_matching_unassigned_tables_in_both_directions() {
        for split in [true, false] {
            let mut grid = active_pair();
            set_pair(&mut grid, f32::from(!split));
            let old = grid.encode_to_vec();
            assert!(verify(&old, &old, split).is_err());
            set_pair(&mut grid, f32::from(split));
            for simple in [true, false] {
                for fault in [
                    "stale",
                    "partial",
                    "mode",
                    "expression",
                    "companion",
                    "duplicate",
                ] {
                    let mut changed = active_pair();
                    set_pair(&mut changed, f32::from(split));
                    let row = &mut changed.chains[2];
                    let records = if simple {
                        &mut row.splitter
                    } else {
                        &mut row.combined_splitter
                    };
                    let value = ParamValue::from_float(f32::from(!split));
                    match fault {
                        "stale" => records[0].params[1].param_values.fill(value),
                        "partial" => records[0].params[1].param_values[7] = value,
                        "mode" => records[0].params[1].scene_mode = true,
                        "expression" => records[0].params[1].expression = Some(1),
                        "duplicate" => records
                            .push(Block::decode(records[0].encode_to_vec().as_slice()).unwrap()),
                        _ => records[0].params[0].param_values[2] = ParamValue::from_float(0.4),
                    }
                    let bad = changed.encode_to_vec();
                    assert!(verify(&old, &bad, split).is_err(), "{fault}");
                    assert!(packet(7, &bad, !split).is_err(), "{fault}");
                }
            }
            grid.chains[2].mixer[0].params[3].param_values[0] = ParamValue::from_float(0.4);
            assert!(verify(&old, &grid.encode_to_vec(), split).is_err());
        }
    }
}
