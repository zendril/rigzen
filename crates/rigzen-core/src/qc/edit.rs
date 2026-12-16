//! Local copies only. Preserve unknown protobuf fields, ordering, routing,
//! MIDI and identifiers by editing fixed-width float leaves in place.
use super::{Snapshot, parse_binary};
use crate::recipe::Difference;
use anyhow::{Context, Result, bail, ensure};
use prost::encoding::{WireType, decode_key, decode_varint};
use std::{collections::BTreeMap, ops::Range};

struct Field {
    tag: u32,
    wire: WireType,
    body: Range<usize>,
}

// All offsets are absolute in the original byte slice. Descend only through
// known message fields. Never scan opaque payloads for patterns.
fn fields(data: &[u8], range: Range<usize>) -> Result<Vec<Field>> {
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

fn messages(fields: &[Field], tag: u32) -> Result<Vec<Range<usize>>> {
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

fn number(data: &[u8], fields: &[Field], tag: u32) -> Result<u64> {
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
                let block = fields(data, block)?;
                let model = number(data, &block, 1)?;
                for (i, span) in messages(&block, 2)?.into_iter().enumerate() {
                    params.insert(format!("{address}.param[{i}]"), Param { model, span });
                }
            }
        }
    }
    Ok(params)
}

fn float_span(data: &[u8], value: Range<usize>) -> Result<Range<usize>> {
    let value = fields(data, value)?;
    let mut leaves = value.iter().filter(|f| matches!(f.tag, 1..=3));
    let leaf = leaves.next().context("missing QC scalar")?;
    ensure!(
        leaf.tag == 2 && leaf.wire == WireType::ThirtyTwoBit && leaves.next().is_none(),
        "expected one unambiguous QC float"
    );
    Ok(leaf.body.clone())
}

// Live editing uses only an already-assigned Gain LEVEL. Locate the
// native leaves independently of any display rounding in a recipe.
pub(crate) fn gain(data: &[u8], key: &str) -> Result<(u32, u32, [f32; 8])> {
    let (row, column) = (0..4u32)
        .flat_map(|r| (0..8u32).map(move |c| (r, c)))
        .find(|(r, c)| key == format!("R{}C{}.param[0]", r + 1, c + 1))
        .context("expected a positional Gain level")?;
    let index = addresses(data)?;
    let param = index.get(key).context("missing Gain level")?;
    let table = fields(data, param.span.clone())?;
    ensure!(
        param.model == 16005 && number(data, &table, 4)? == 1 && number(data, &table, 1)? == 0,
        "expected scene-assigned Gain LEVEL without expression control"
    );
    let spans = messages(&table, 5)?;
    ensure!(spans.len() == 8, "expected eight Gain values");
    let mut values = [0.0; 8];
    for (value, span) in values.iter_mut().zip(spans) {
        *value = f32::from_le_bytes(data[float_span(data, span)?].try_into()?);
        ensure!((0.0..=1.0).contains(value), "invalid normalized Gain level");
    }
    Ok((row, column, values))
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
