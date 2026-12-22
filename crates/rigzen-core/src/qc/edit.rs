//! Local copies only. Preserve unknown protobuf fields, ordering, routing,
//! MIDI and identifiers by editing fixed-width float leaves in place.
use super::{Snapshot, parse_binary};
use crate::recipe::Difference;
use anyhow::{Context, Result, bail, ensure};
use prost::encoding::{WireType, decode_key, decode_varint};
use std::{collections::BTreeMap, ops::Range};

pub(super) struct Field {
    pub(super) tag: u32,
    pub(super) wire: WireType,
    pub(super) body: Range<usize>,
}

// All offsets are absolute in the original byte slice. Descend only through
// known message fields. Never scan opaque payloads for patterns.
pub(super) fn fields(data: &[u8], range: Range<usize>) -> Result<Vec<Field>> {
    let end = range.end;
    let mut rest = &data[range];
    let mut out = Vec::new();
    while !rest.is_empty() {
        let (tag, wire) = decode_key(&mut rest)?;
        let len = match wire {
            WireType::Varint => {
                let mut tmp = rest;
                decode_varint(&mut tmp)?;
                rest.len() - tmp.len()
            }
            WireType::ThirtyTwoBit => 4,
            WireType::SixtyFourBit => 8,
            WireType::LengthDelimited => usize::try_from(decode_varint(&mut rest)?)?,
            _ => bail!("unsupported QC protobuf group"),
        };
        let start = end - rest.len();
        rest = rest.get(len..).context("truncated QC field")?;
        out.push(Field {
            tag,
            wire,
            body: start..start + len,
        });
    }
    Ok(out)
}

pub(super) fn messages(fields: &[Field], tag: u32) -> Result<Vec<Range<usize>>> {
    fields
        .iter()
        .filter(|f| f.tag == tag)
        .map(|f| {
            ensure!(
                f.wire == WireType::LengthDelimited,
                "invalid QC message type"
            );
            Ok(f.body.clone())
        })
        .collect()
}

pub(super) fn number(data: &[u8], fields: &[Field], tag: u32) -> Result<u64> {
    let mut found = fields.iter().filter(|f| f.tag == tag);
    let Some(f) = found.next() else { return Ok(0) };
    ensure!(
        f.wire == WireType::Varint && found.next().is_none(),
        "ambiguous QC numeric field"
    );
    Ok(decode_varint(&mut &data[f.body.clone()])?)
}

struct Param {
    model: u64,
    block: Range<usize>,
    position: Option<(usize, usize, usize)>,
    span: Range<usize>,
}

fn addresses(data: &[u8]) -> Result<BTreeMap<String, Param>> {
    let mut params = BTreeMap::new();
    let root = fields(data, 0..data.len())?;
    for (row, chain) in messages(&root, 11)?.into_iter().enumerate() {
        let chain = fields(data, chain)?;
        for (tag, lane) in [
            (5, "models"),
            (7, "splitter"),
            (8, "mixer"),
            (9, "output_control"),
            (12, "combined_splitter"),
            (13, "input_control"),
        ] {
            for (n, block) in messages(&chain, tag)?.into_iter().enumerate() {
                let address = if tag == 5 {
                    format!("R{}C{}", row + 1, n + 1)
                } else {
                    format!("R{}.{lane}[{n}]", row + 1)
                };
                let extent = block.clone();
                let block = fields(data, block)?;
                let model = number(data, &block, 1)?;
                for (i, span) in messages(&block, 2)?.into_iter().enumerate() {
                    let position = (tag == 5).then_some((row, n, i));
                    params.insert(
                        format!("{address}.param[{i}]"),
                        Param {
                            model,
                            position,
                            block: extent.clone(),
                            span,
                        },
                    );
                }
            }
        }
    }
    Ok(params)
}

pub(super) fn float_span(data: &[u8], value: Range<usize>) -> Result<Range<usize>> {
    let value = fields(data, value)?;
    let mut leaves = value.iter().filter(|f| matches!(f.tag, 1..=3));
    let leaf = leaves.next().context("missing QC scalar")?;
    ensure!(
        leaf.tag == 2 && leaf.wire == WireType::ThirtyTwoBit && leaves.next().is_none(),
        "expected one unambiguous QC float"
    );
    Ok(leaf.body.clone())
}

pub(crate) struct Scalar {
    pub row: u32,
    pub column: u32,
    pub index: u32,
    pub model: u32,
    pub from: f32,
    pub to: f32,
    pub after_sha256: String,
}

// This allowlist is deliberately narrower than the offline catalog. Do not
// promote new parameters to hardware access merely by adding a range.
pub(super) fn supported(model: u32, index: usize, scene: bool) -> bool {
    super::models::control(model, index).is_some_and(|c| c.live(scene))
}

// A direct trial proves the inserted block with its extra native field and
// all eight scene values. Older static bindings have their own layouts.
fn require_trial_shape(data: &[u8], param: &Param, values: usize) -> Result<()> {
    let block = fields(data, param.block.clone())?;
    let registered = super::models::fields(u32::try_from(param.model)?)
        .context("missing qualified QC layout")?;
    ensure!(
        values == 8
            && messages(&block, 2)?.len() == registered.len() + 1
            && number(data, &block, 7)? == 0
            && number(data, &block, 8)? == 0,
        "QC block differs from the qualified control layout"
    );
    Ok(())
}

// Derive each intermediate grid directly from the staged float spans.
// A single send can only target the active scene or a uniform static table.
pub(crate) fn scalars(
    pair: &crate::stage::Pair,
    changes: &[Difference],
    active: char,
    device: &str,
) -> Result<Vec<Scalar>> {
    let data = &pair.original;
    ensure!(data.len() == pair.candidate.len(), "QC grid size changed");
    let params = addresses(data)?;
    let mut working = data.clone();
    let mut result = Vec::new();
    for change in changes {
        let setting = &change.setting;
        let param = params
            .get(&setting.address)
            .context("missing QC parameter")?;
        let (row, col, index) = param.position.context("live edits require a grid model")?;
        let model = u32::try_from(param.model)?;
        let scene = setting.scene.is_some();
        let registered = supported(model, index, scene);
        ensure!(
            row < 4
                && col < 8
                && (registered
                    || crate::inventory::profile::qualification::direct(
                        device, model, index, scene
                    ))
                && super::catalog::range(model, index).is_some(),
            "unsupported live QC control"
        );
        ensure!(
            setting.scene.is_none_or(|letter| letter == active),
            "only the active QC scene can be edited"
        );
        let table = fields(data, param.span.clone())?;
        ensure!(
            number(data, &table, 4)? == u64::from(scene)
                && number(data, &table, 1)? == 0
                && table.iter().all(|f| matches!(f.tag, 1..=6))
                && (!table.iter().any(|f| f.tag == 6) || number(data, &table, 6)? == index as u64),
            "expression, dynamic or ambiguous QC parameter"
        );
        let values = messages(&table, 5)?;
        if !registered {
            require_trial_shape(data, param, values.len())?;
        }
        ensure!(
            values.len() == 8 || (!scene && values.len() == 1),
            "invalid QC value table"
        );
        let mut difference = None;
        for (i, value) in values.into_iter().enumerate() {
            let span = float_span(data, value)?;
            let from = f32::from_le_bytes(data[span.clone()].try_into()?);
            let to = f32::from_le_bytes(pair.candidate[span.clone()].try_into()?);
            ensure!(
                (0.0..=1.0).contains(&from) && (0.0..=1.0).contains(&to),
                "invalid normalized QC control"
            );
            if scene && i != active as usize - 'A' as usize {
                ensure!(from.to_bits() == to.to_bits(), "another QC scene changed");
                continue;
            }
            ensure!(from != to, "no native QC change");
            let bits = (from.to_bits(), to.to_bits());
            ensure!(
                *difference.get_or_insert(bits) == bits,
                "nonuniform static QC values"
            );
            working[span.clone()].copy_from_slice(&pair.candidate[span]);
        }
        let (from, to) = difference.context("no selected QC value")?;
        result.push(Scalar {
            row: row.try_into()?,
            column: col.try_into()?,
            index: index.try_into()?,
            model,
            from: f32::from_bits(from),
            to: f32::from_bits(to),
            after_sha256: crate::digest(&working),
        });
    }
    ensure!(working == pair.candidate, "unplanned QC changes");
    Ok(result)
}

pub(crate) fn render(source: &Snapshot, changes: &[&Difference]) -> Result<Vec<u8>> {
    let data = source
        .native
        .as_deref()
        .context("QC staging requires a binary preset")?;
    let index = addresses(data)?;
    let mut expected = parse_binary(data)?;
    let mut output = data.to_vec();
    for change in changes {
        let setting = &change.setting;
        let key = &setting.address;
        let param = index.get(key).context("missing positional QC parameter")?;
        ensure!(
            setting.model.map(u64::from) == Some(param.model),
            "QC model mismatch"
        );
        let table = fields(data, param.span.clone())?;
        let scene = setting.scene;
        ensure!(
            number(data, &table, 4)? == u64::from(scene.is_some()),
            "QC scene mode mismatch"
        );
        let values = messages(&table, 5)?;
        let positions = if let Some(letter) = scene {
            ensure!(
                values.len() == 8 && ('A'..='H').contains(&letter),
                "invalid QC scene assignment"
            );
            let i = letter as usize - 'A' as usize;
            i..i + 1
        } else {
            ensure!(
                matches!(values.len(), 1 | 8),
                "ambiguous static QC value count"
            );
            0..values.len()
        };
        let p = expected
            .parameters
            .get_mut(key)
            .context("unsupported QC control")?;
        let old = p
            .range
            .normalize(change.observed)
            .context("invalid observed QC scale")? as f32;
        let new = p
            .range
            .normalize(setting.value)
            .context("invalid requested QC scale")? as f32;
        ensure!(new != old, "no native QC difference");
        let raw: serde_json::Value = serde_json::from_str(&serde_json::to_string(&new)?)?;
        for i in positions {
            let span = float_span(data, values[i].clone())?;
            ensure!(
                f32::from_le_bytes(data[span.clone()].try_into()?) == old,
                "QC working value differs from review"
            );
            output[span].copy_from_slice(&new.to_le_bytes());
            let slot = if scene.is_some() {
                &mut expected
                    .scene_controls
                    .get_mut(key)
                    .context("missing scene control")?[i]
            } else {
                &mut expected
                    .static_controls
                    .get_mut(key)
                    .context("missing static control")?[i]
            };
            *slot = serde_json::json!({"float_value":raw});
            p.display[i] = p
                .range
                .display(raw.as_f64().context("invalid QC readback")?);
        }
    }
    // Use the independent prost decoder to check the entire projection,
    // including every other scene, repeated model, bypass and MIDI table.
    let readback = parse_binary(&output)?;
    ensure!(
        serde_json::to_value(readback)? == serde_json::to_value(expected)?,
        "QC candidate differs outside the approved changes"
    );
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use prost::encoding::{encode_key, encode_varint};

    #[test]
    fn direct_trials_require_the_measured_block_and_all_eight_values() {
        let check = |width: usize, values, flag| {
            let mut data = Vec::new();
            encode_key(1, WireType::Varint, &mut data);
            encode_varint(8, &mut data);
            for _ in 0..width {
                encode_key(2, WireType::LengthDelimited, &mut data);
                encode_varint(0, &mut data);
            }
            if let Some(tag) = flag {
                encode_key(tag, WireType::Varint, &mut data);
                encode_varint(1, &mut data);
            }
            let param = Param {
                model: 8,
                position: Some((0, 0, 0)),
                block: 0..data.len(),
                span: 0..0,
            };
            require_trial_shape(&data, &param, values)
        };
        assert!(check(8, 8, None).is_ok());
        for width in [1, 7, 9] {
            assert!(check(width, 8, None).is_err());
        }
        assert!(check(8, 1, None).is_err());
        for tag in [7, 8] {
            assert!(check(8, 8, Some(tag)).is_err());
        }
    }
}
