//! Comparison of positional native messages. Preserve the bytes of every
//! field outside the requested cell, including unknown protobuf fields.
use crate::qc::{
    edit::{fields, float_span, messages, number},
    source::repository::Trial,
};
use anyhow::{Context, Result, ensure};
use prost::Message;
use prost::encoding::WireType;
use std::ops::Range;

fn unchanged_except(
    data: &[u8],
    range: Range<usize>,
    skip: impl Fn(u32, usize) -> bool,
) -> Result<Vec<(u32, WireType, &[u8])>> {
    let mut ordinal = std::collections::BTreeMap::<u32, usize>::new();
    let mut keep = vec![];
    for f in fields(data, range)? {
        let i = ordinal.entry(f.tag).or_default();
        if !skip(f.tag, *i) {
            keep.push((f.tag, f.wire, &data[f.body]));
        }
        *i += 1;
    }
    Ok(keep)
}

fn row(data: &[u8], tag: u32, r: usize) -> Result<Range<usize>> {
    let lanes = messages(&fields(data, 0..data.len())?, tag)?;
    ensure!(lanes.len() == 4 && r < 4, "expected four QC lanes");
    Ok(lanes[r].clone())
}

fn block(data: &[u8], r: usize, c: usize) -> Result<Range<usize>> {
    let cells = messages(&fields(data, row(data, 11, r)?)?, 5)?;
    ensure!(cells.len() == 8 && c < 8, "expected eight QC cells");
    Ok(cells[c].clone())
}

pub(super) fn inserted(before: &[u8], after: &[u8], trial: &Trial) -> Result<()> {
    inserted_at(before, after, trial, 0)
}

pub(super) fn inserted_at(before: &[u8], after: &[u8], trial: &Trial, column: usize) -> Result<()> {
    insertion(before, after, trial, 2, column, (0, 0))
}

/// Preserve the exact native split representation in both directions.
/// Unknown fields are never discarded when moving the endpoints.
pub(in crate::qc) fn require_split(
    data: &[u8],
    lane: usize,
    expected: &crate::qc::preset::Split,
) -> Result<()> {
    ensure!(matches!(lane, 0 | 2), "invalid QC split row");
    let points = messages(&fields(data, row(data, 11, lane)?)?, 6)?;
    ensure!(
        points.len() == 1 && data[points[0].clone()] == expected.encode_to_vec(),
        "QC split or merge differs from the approved route on row {}",
        lane + 1
    );
    Ok(())
}

/// Port and split operations change only the named fields of this lane.
/// Ignore device-managed DSP layout codes, including on generated models
/// that have no standalone preset projection.
pub(in crate::qc) fn route(
    before: &[u8],
    after: &[u8],
    lane: usize,
    ports: Option<(u32, u32)>,
    points: Option<(&crate::qc::preset::Split, &crate::qc::preset::Split)>,
) -> Result<()> {
    let skip = |tag, i| matches!(tag, 20 | 21) || (tag == 11 && i == lane);
    ensure!(
        unchanged_except(before, 0..before.len(), skip)?
            == unchanged_except(after, 0..after.len(), skip)?,
        "routing changed other QC lanes, bypass or preset metadata"
    );
    let a = row(before, 11, lane)?;
    let b = row(after, 11, lane)?;
    let omit = |tag, _| {
        if ports.is_some() {
            matches!(tag, 1 | 2)
        } else {
            tag == 6
        }
    };
    ensure!(
        unchanged_except(before, a.clone(), omit)? == unchanged_except(after, b.clone(), omit)?,
        "routing changed another QC field on the same lane"
    );
    let from = fields(before, a)?;
    let to = fields(after, b)?;
    match (ports, points) {
        (Some((input, output)), None) => {
            let expected = (u64::from(input), u64::from(output));
            ensure!(
                (number(before, &from, 1)?, number(before, &from, 2)?) != expected
                    && (number(after, &to, 1)?, number(after, &to, 2)?) == expected,
                "QC ports differ from the approved route"
            );
        }
        (None, Some((previous, target))) => {
            ensure!(previous != target, "redundant QC split change");
            require_split(before, lane, previous)?;
            require_split(after, lane, target)?;
        }
        _ => anyhow::bail!("ambiguous QC route change"),
    }
    Ok(())
}

/// The lower lane going away must still be the exact blank lane, except
/// for its approved ports and the sole block and mask being removed.
/// For a split, compare the original upper mixer and splitters too.
pub(in crate::qc) fn check_retiring_lane(
    blank: &[u8],
    data: &[u8],
    lane: usize,
    column: usize,
) -> Result<()> {
    ensure!(matches!(lane, 1..=3) && column < 8, "invalid QC retirement");
    for (tag, item) in [(11, 5), (18, 1)] {
        let omit = |t, i| (tag == 11 && matches!(t, 1 | 2)) || (t == item && i == column);
        ensure!(
            unchanged_except(blank, row(blank, tag, lane)?, omit)?
                == unchanged_except(data, row(data, tag, lane)?, omit)?,
            "QC retiring lane contains other models, masks or settings"
        );
    }
    if lane == 2 {
        // Unlink requires all of R4 to be untouched.
        for tag in [11, 18] {
            ensure!(
                blank[row(blank, tag, 3)?] == data[row(data, tag, 3)?],
                "cannot unlink with an edited fourth QC row"
            );
        }
    } else {
        let omit = |t, _| matches!(t, 1 | 2 | 5 | 6);
        ensure!(
            unchanged_except(blank, row(blank, 11, lane - 1)?, omit)?
                == unchanged_except(data, row(data, 11, lane - 1)?, omit)?,
            "restore QC lane and mixer settings before collapsing the split"
        );
    }
    Ok(())
}

pub(in crate::qc) fn unchanged_outside_cells(
    before: &[u8],
    after: &[u8],
    lane: usize,
    columns: &[usize],
) -> Result<()> {
    let cells = columns.iter().map(|&c| (lane, c)).collect::<Vec<_>>();
    unchanged_except_cells(before, after, &cells)
}

pub(super) fn unchanged_except_cells(
    before: &[u8],
    after: &[u8],
    cells: &[(usize, usize)],
) -> Result<()> {
    // The QC owns DSP layout codes. No other metadata may move.
    let touched = |i| cells.iter().any(|&(r, _)| r == i);
    let layout = |tag, i| matches!(tag, 20 | 21) || (matches!(tag, 11 | 18) && touched(i));
    ensure!(
        unchanged_except(before, 0..before.len(), layout)?
            == unchanged_except(after, 0..after.len(), layout)?,
        "structural change affected unrelated QC lanes or metadata"
    );
    for lane in (0..4).filter(|&i| touched(i)) {
        for (tag, item) in [(11, 5), (18, 1)] {
            let a = row(before, tag, lane)?;
            let b = row(after, tag, lane)?;
            let skip = |t, i| t == item && cells.contains(&(lane, i));
            ensure!(
                unchanged_except(before, a, skip)? == unchanged_except(after, b, skip)?,
                "structural change affected neighbors or routing"
            );
        }
    }
    Ok(())
}

pub(in crate::qc) fn cell_bytes(data: &[u8], column: usize) -> Result<(&[u8], &[u8])> {
    cell_at(data, 0, column)
}

pub(in crate::qc) fn cabinet_start(data: &[u8]) -> Result<[String; 2]> {
    let (cell, mask) = cell_at(data, 2, 0)?;
    Ok([crate::digest(cell), crate::digest(mask)])
}

pub(super) fn cell_at(data: &[u8], lane: usize, column: usize) -> Result<(&[u8], &[u8])> {
    let masks = messages(&fields(data, row(data, 18, lane)?)?, 1)?;
    ensure!(masks.len() == 8 && column < 8, "invalid QC bypass row");
    Ok((
        &data[block(data, lane, column)?],
        &data[masks[column].clone()],
    ))
}

pub(in crate::qc) fn insertion(
    before: &[u8],
    after: &[u8],
    trial: &Trial,
    lane: usize,
    column: usize,
    ports: (u32, u32),
) -> Result<()> {
    unchanged_outside_cells(before, after, lane, &[column])?;
    let m = fields(after, block(after, lane, column)?)?;
    ensure!(
        number(before, &fields(before, block(before, lane, column)?)?, 1)? == 0
            && number(after, &m, 1)? == u64::from(trial.id),
        "QC returned a different model or no insertion"
    );
    ensure!(
        messages(&m, 2)?.len() == trial.count + 1,
        "QC inserted parameter count differs from the resolved catalog"
    );
    let p = crate::qc::decode_binary(after)?;
    ensure!(
        p.bypass.len() == 4
            && p.bypass[lane].columns.len() == 8
            && (p.chains[lane].in_portid, p.chains[lane].out_portid) == ports,
        "unexpected QC bypass or routing shape"
    );
    Ok(())
}

/// Project only an unassigned, uniform eight-scene bypass mask. A flag
/// changes the embedded protobuf lengths. Require the original mask row to
/// round-trip exactly and preserve everything outside its length and body.
pub(super) fn bypass(data: &[u8], column: u8, model: u32) -> Result<(bool, Vec<u8>)> {
    bypass_at(data, 2, column, model)
}

pub(in crate::qc) fn bypass_at(
    data: &[u8],
    lane: usize,
    column: u8,
    model: u32,
) -> Result<(bool, Vec<u8>)> {
    with_bypass(data, lane, column, model, |b| {
        ensure!(b.scene_mode == Some(false), "unverified QC bypass scope");
        let from = b.scenes[0].bypass;
        ensure!(
            b.scenes.iter().all(|x| x.bypass == from),
            "nonuniform QC bypass"
        );
        b.scenes.fill(crate::qc::preset::Flag { bypass: !from });
        Ok(from)
    })
}

/// The generated scene trial and connected editor must both see the
/// reviewed native width and an untouched zero trailer at this exact cell.
/// Validate its wire representation before using the following address.
pub(in crate::qc) fn check_bypass_address(
    data: &[u8],
    lane: usize,
    column: u8,
    trial: &Trial,
) -> Result<()> {
    use crate::qc::preset::{Expression, Param, ParamValue};
    let cell = fields(data, block(data, lane, column.into())?)?;
    let params = messages(&cell, 2)?;
    let expression = messages(&cell, 3)?;
    let trailer = Param {
        expression: Some(0),
        expression_min: Some(0.),
        expression_max: Some(1.),
        param_values: vec![ParamValue::from_float(0.); 8],
        ..Default::default()
    };
    ensure!(
        number(data, &cell, 1)? == u64::from(trial.id)
            && number(data, &cell, 7)? == 0
            && number(data, &cell, 8)? == 0
            && params.len() == trial.measured_bypass_index()?
            && data[params[trial.count].clone()] == trailer.encode_to_vec()
            && expression.len() <= 1
            && messages(&cell, 4)?.is_empty(),
        "QC scene bypass address, expression or trailer changed"
    );
    if let Some(span) = expression.first() {
        let bytes = &data[span.clone()];
        let e = Expression::decode(bytes)?;
        ensure!(
            e.encode_to_vec() == bytes
                && e.expression.unwrap_or_default() == 0
                && e.expression_min.unwrap_or_default() == 0.
                && e.expression_max.unwrap_or(1.) == 1.,
            "QC bypass has an expression assignment"
        );
    }
    Ok(())
}

pub(in crate::qc) fn assign_bypass(
    data: &[u8],
    lane: usize,
    column: u8,
    model: u32,
) -> Result<(bool, Vec<u8>)> {
    with_bypass(data, lane, column, model, |b| {
        let from = b.scenes[0].bypass;
        ensure!(
            b.scene_mode == Some(false) && b.scenes.iter().all(|v| v.bypass == from),
            "unverified shared QC bypass"
        );
        b.scene_mode = Some(true);
        Ok(from)
    })
}

pub(in crate::qc) fn scene_bypass(
    data: &[u8],
    lane: usize,
    column: u8,
    model: u32,
    scene: usize,
    value: bool,
) -> Result<Vec<u8>> {
    Ok(with_bypass(data, lane, column, model, |b| {
        ensure!(
            b.scene_mode == Some(true) && scene < 8,
            "missing QC bypass assignment"
        );
        b.scenes[scene].bypass = value;
        Ok(())
    })?
    .1)
}

pub(in crate::qc) fn with_bypass<T>(
    data: &[u8],
    lane: usize,
    column: u8,
    model: u32,
    edit: impl FnOnce(&mut crate::qc::preset::Bypass) -> Result<T>,
) -> Result<(T, Vec<u8>)> {
    let mut preset = crate::qc::decode_binary(data)?;
    let c = usize::from(column);
    let cell = preset
        .chains
        .get(lane)
        .and_then(|r| r.models.get(c))
        .context("missing QC bypass block")?;
    ensure!(
        cell.hash == model
            && model != 0
            && !cell.sidechain_sink_flag.unwrap_or(false)
            && !cell.sidechain_source_flag.unwrap_or(false)
            && cell.expression_bypass_info.is_empty()
            && cell
                .bypass_expression
                .iter()
                .all(|e| matches!(e.expression, None | Some(0))),
        "unexpected QC bypass assignment"
    );
    let span = row(data, 18, lane)?;
    let mask = &mut preset.bypass[lane];
    let old = mask.encode_length_delimited_to_vec();
    let start = span
        .end
        .checked_sub(old.len())
        .context("short QC bypass mask")?;
    ensure!(
        mask.columns.len() == 8
            && c < 8
            && mask.encode_to_vec() == data[span.clone()]
            && data[start..span.end] == old,
        "unknown QC bypass fields"
    );
    let b = &mut mask.columns[c];
    ensure!(b.scenes.len() == 8, "unverified QC bypass scope");
    let from = edit(b)?;
    let mut next = data.to_vec();
    next.splice(start..span.end, mask.encode_length_delimited_to_vec());
    Ok((from, next))
}

/// Preserve every byte outside one canonical, unassigned text parameter
/// and its containing protobuf lengths. Never re-encode the entire preset.
pub(super) fn selector(
    data: &[u8],
    column: u8,
    field: &crate::qc::assets::Selector,
    require_empty: bool,
) -> Result<Vec<u8>> {
    Ok(selector_at(data, 2, column, field, require_empty)?.1)
}

pub(in crate::qc) fn selector_at(
    data: &[u8],
    r: usize,
    column: u8,
    field: &crate::qc::assets::Selector,
    require_empty: bool,
) -> Result<(String, Vec<u8>)> {
    project_selector(
        data,
        r,
        column,
        field.model,
        field.index,
        field.value(),
        require_empty,
    )
}

pub(in crate::qc) fn project_selector(
    data: &[u8],
    r: usize,
    column: u8,
    model: u32,
    index: usize,
    value: crate::qc::preset::ParamValue,
    require_empty: bool,
) -> Result<(String, Vec<u8>)> {
    let lane = row(data, 11, r)?;
    let cell = block(data, r, column.into())?;
    let m = fields(data, cell.clone())?;
    ensure!(
        number(data, &m, 1)? == u64::from(model)
            && number(data, &m, 7)? == 0
            && number(data, &m, 8)? == 0,
        "QC loader or sidechain changed"
    );
    let span = messages(&m, 2)?
        .get(index)
        .context("missing QC file parameter")?
        .clone();
    let mut p = crate::qc::preset::Param::decode(&data[span.clone()])?;
    ensure!(
        p.encode_to_vec() == data[span.clone()]
            && matches!(p.expression, None | Some(0))
            && !p.scene_mode
            && p.param_values.len() == 8,
        "unverified QC file assignment"
    );
    let first = &p.param_values[0];
    let old = first.clone().into_raw()?;
    let text = old["string_value"]
        .as_str()
        .context("expected a QC file string")?;
    ensure!(
        (!require_empty || text.is_empty())
            && p.param_values
                .iter()
                .all(|v| v.encode_to_vec() == first.encode_to_vec()),
        "nonuniform or preselected QC file"
    );
    p.param_values.fill(value);
    let mut out = data.to_vec();
    out.splice(span.clone(), p.encode_to_vec());
    for body in [span, cell, lane] {
        let mut old = vec![];
        prost::encoding::encode_varint(body.len() as u64, &mut old);
        let offset = body
            .start
            .checked_sub(old.len())
            .context("invalid QC length")?;
        ensure!(
            data[offset..body.start] == old,
            "unexpected QC length prefix"
        );
        let new_len = out
            .len()
            .checked_sub(data.len() - body.len())
            .context("invalid QC selector length")?;
        let mut new = vec![];
        prost::encoding::encode_varint(new_len as u64, &mut new);
        out.splice(offset..body.start, new);
    }
    Ok((text.to_owned(), out))
}

/// Only uniform unassigned eight-scene floats. Return the exact expected
/// buffer after a single shared edit, without reserializing a preset.
pub(super) fn scalar(data: &[u8], model: u32, index: usize, to: f32) -> Result<(f32, Vec<u8>)> {
    scalar_at(data, 2, 0, model, index, to)
}

pub(in crate::qc) fn scalar_at(
    data: &[u8],
    row: usize,
    col: usize,
    model: u32,
    index: usize,
    to: f32,
) -> Result<(f32, Vec<u8>)> {
    ensure!(
        index < 128 && (0.0..=1.0).contains(&to),
        "invalid QC probe target"
    );
    let table = numeric_table(data, row, col, model, index, false)?;
    let mut changed = data.to_vec();
    for leaf in table.leaves {
        changed[leaf].copy_from_slice(&to.to_le_bytes());
    }
    Ok((table.values[0], changed))
}

pub(in crate::qc) struct NumericTable {
    pub mode: Option<Range<usize>>,
    pub values: [f32; 8],
    pub leaves: Vec<Range<usize>>,
}

impl NumericTable {
    /// Missing tags decode as zero on the wire. A fixed-mode dependency
    /// requires the canonical shared flag as well as eight uniform values.
    pub(in crate::qc) fn require_shared(&self, data: &[u8]) -> Result<()> {
        ensure!(
            self.mode
                .as_ref()
                .is_some_and(|mode| data[mode.clone()] == [0]),
            "missing or noncanonical QC shared mode"
        );
        Ok(())
    }
}

/// Only a shared table may be promoted to scene mode. Revisions of an
/// assigned table can touch one float at a time.
pub(in crate::qc) fn numeric_table(
    data: &[u8],
    row: usize,
    col: usize,
    model: u32,
    index: usize,
    assigned: bool,
) -> Result<NumericTable> {
    ensure!(index < 128, "invalid QC control index");
    numeric_field(data, block(data, row, col)?, model, index, assigned)
}

pub(in crate::qc) fn mixer_table(
    data: &[u8],
    lane: u8,
    model: u32,
    index: usize,
    assigned: bool,
) -> Result<NumericTable> {
    ensure!(matches!(lane, 0 | 2), "invalid QC mixer row");
    let mixers = messages(&fields(data, row(data, 11, usize::from(lane))?)?, 8)?;
    ensure!(mixers.len() == 1, "expected one row {} QC mixer", lane + 1);
    numeric_field(data, mixers[0].clone(), model, index, assigned)
}

/// A single addressed stereo request also changes the simple splitter.
/// Keep both addresses private to the stereo checks.
pub(super) fn stereo_tables(data: &[u8]) -> Result<[NumericTable; 2]> {
    let lane = fields(data, row(data, 11, 2)?)?;
    let selector = |tag, model| -> Result<NumericTable> {
        let records = messages(&lane, tag)?;
        ensure!(records.len() == 1, "expected one QC splitter {model}");
        let table = numeric_field(data, records[0].clone(), model, 1, false)?;
        table.require_shared(data)?;
        Ok(table)
    };
    Ok([selector(7, 10002)?, selector(12, 10004)?])
}

fn numeric_field(
    data: &[u8],
    block: Range<usize>,
    model: u32,
    index: usize,
    assigned: bool,
) -> Result<NumericTable> {
    let m = fields(data, block)?;
    ensure!(
        number(data, &m, 1)? == u64::from(model)
            && number(data, &m, 7)? == 0
            && number(data, &m, 8)? == 0,
        "changed model or sidechain"
    );
    let span = messages(&m, 2)?
        .get(index)
        .context("missing QC parameter")?
        .clone();
    let table = fields(data, span)?;
    ensure!(
        number(data, &table, 1)? == 0
            && number(data, &table, 4)? == u64::from(assigned)
            && table.iter().all(|f| matches!(f.tag, 1..=6))
            && (!table.iter().any(|f| f.tag == 6) || number(data, &table, 6)? == index as u64),
        "unverified QC parameter assignment"
    );
    let values = messages(&table, 5)?;
    ensure!(values.len() == 8, "incomplete QC scene table");
    let mut result = NumericTable {
        mode: table.iter().find(|f| f.tag == 4).map(|f| f.body.clone()),
        values: [0.; 8],
        leaves: Vec::with_capacity(8),
    };
    for (i, value) in values.into_iter().enumerate() {
        let leaf = float_span(data, value)?;
        let from = f32::from_le_bytes(data[leaf.clone()].try_into()?);
        result.values[i] = from;
        ensure!(
            (0.0..=1.0).contains(&from)
                && (assigned || result.values[0].to_bits() == from.to_bits()),
            "invalid or nonuniform QC value"
        );
        result.leaves.push(leaf);
    }
    Ok(result)
}
