//! Offline rendering for the measured A Room v3 / B Default layout only.
//! Preserves opaque native data. No inference about import compatibility.
use super::{Buffer, Program, parse};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize)]
pub struct Field {
    pub key: &'static str,
    pub name: &'static str,
    pub unit: &'static str,
    pub min: f64,
    pub max: f64,
}

pub(super) const fn control(
    key: &'static str,
    name: &'static str,
    unit: &'static str,
    min: f64,
    max: f64,
) -> Field {
    Field {
        key,
        name,
        unit,
        min,
        max,
    }
}

/// Bounds are native values from the observed control properties. Some
/// controls have a nonlinear or many-to-one display conversion.
pub const ROOM: &[Field] = &[
    control("mmix", "Mix", "%", 0., 100.),
    control("dcay", "Decay", "s", 0., 99.),
    control("size", "Size", "raw", 0., 100.),
    control("pdly", "Pre Delay", "ms", 0., 500.),
    control("ermx", "Reflection", "raw", 0., 100.),
    control("diff", "Diffusion", "raw", 0., 100.),
    control("lolv", "Low Level", "raw", -100., 100.),
    control("hilv", "High Level", "raw", -100., 100.),
    control("hifq", "High Frequency", "Hz", 1000., 8000.),
    control("mod_", "Mod Level", "raw", 0., 100.),
];

pub fn field(key: &str) -> Option<&'static Field> {
    ROOM.iter().find(|f| f.key == key)
}

pub fn is_room(program: &Program) -> bool {
    program.algorithm_data.len() == 1
        && program.algorithm_data.get(&'A').is_some_and(|a| {
            a.get("algorithm_name").is_some_and(|v| v == "Room")
                && a.get("product_id")
                    .is_some_and(|v| v == "com.eventide.h9.room")
                && a.get("version").is_some_and(|v| v == "3")
        })
        && program.preset_labels.get(&'A').is_some_and(|v| v == "Room")
        && program
            .preset_labels
            .get(&'B')
            .is_some_and(|v| v == "Default")
}

fn payload(buf: &Buffer<'_>) -> Result<usize> {
    let root = buf.follow(0)?;
    buf.required(buf.required(root, 2)?, 0)
}

// The observed encoder emits compact JSON. Preserve whitespace, ordering,
// unrecognized fields and number spelling everywhere outside the requested tokens.
pub(super) fn replace(raw: &mut String, key: &str, value: f64) -> Result<()> {
    let needle = format!(r#""{key}":"#);
    let mut hits = raw.match_indices(&needle);
    let start = hits.next().context("unsupported H90 field encoding")?.0 + needle.len();
    ensure!(hits.next().is_none(), "ambiguous H90 field");
    let digits = raw[start..]
        .find([',', '}'])
        .context("unterminated H90 field")?;
    let end = start + digits;
    serde_json::from_str::<f64>(&raw[start..end])?;
    raw.replace_range(start..end, &serde_json::to_string(&value)?);
    Ok(())
}

pub(super) fn checked_displacement(
    buf: &Buffer<'_>,
    table: usize,
    limit: usize,
) -> Result<(usize, i32)> {
    ensure!(table < limit, "unexpected H90 table after payload");
    let displacement = i32::from_le_bytes(buf.read(table)?);
    let vt = usize::try_from(table as i64 - i64::from(displacement))?;
    // Check both the signed displacement and the referenced table header.
    buf.field_pos(table, 0, 1)?;
    Ok((vt, displacement))
}

pub(super) fn shift_a(
    buf: &Buffer<'_>,
    start: usize,
    end: usize,
    encoded: &[u8],
    pair: bool,
) -> Result<Vec<u8>> {
    ensure!(buf.follow(0)? == 16, "unsupported native root");
    let a = buf.required(16, 2)?;
    let layout = if pair {
        matches!(start.checked_sub(a), Some(356 | 424)) && buf.0.len() - end == 1964
    } else {
        a == 244
            && matches!(start, 600 | 668)
            && matches!(buf.0.len() - end, 1976 | 1980 | 1984 | 1988)
    };
    ensure!(layout, "unsupported H90 vector layout");
    let delta = i32::try_from(encoded.len())? - i32::try_from(end - start)?;
    let mut output = buf.0[..start].to_vec();
    output.extend(encoded);
    output.extend_from_slice(&buf.0[end..]);
    output[start - 4..start].copy_from_slice(&u32::try_from(encoded.len() + 1)?.to_le_bytes());

    // Only the metadata and global settings root pointers cross the payload.
    for (index, offset) in [(0, 1384), (1, 12)] {
        let pos = buf
            .field_pos(16, index, 4)?
            .context("missing H90 pointer")?;
        ensure!(
            pos == 20 + 4 * index && buf.follow(pos)? == end + offset,
            "unexpected H90 metadata location"
        );
        let new = u32::try_from(buf.number(pos)?)?
            .checked_add_signed(delta)
            .context("H90 pointer overflow")?;
        output[pos..pos + 4].copy_from_slice(&new.to_le_bytes());
    }

    // Both sides use shared vtables. Distances for tables preceding the
    // vector shift by -delta if their vtable follows it.
    let mut visited = BTreeSet::new();
    for (index, expected) in [(2, a), (3, if pair { 36 } else { 44 })] {
        let block = buf.required(16, index)?;
        ensure!(
            block == expected && checked_displacement(buf, block, start - 4)?.0 < start - 4,
            "unsupported H90 block"
        );
        let props = buf.required(block, 1)?;
        ensure!(
            buf.number(props)? == 7 && props + 32 <= start - 4,
            "unsupported H90 properties"
        );
        for i in 1..=7 {
            let prop = buf.follow(props + 4 * i)?;
            for table in [prop, buf.required(prop, 2)?] {
                let (vt, dist) = checked_displacement(buf, table, start - 4)?;
                ensure!(
                    table >= 36 && visited.insert(table),
                    "unexpected H90 table overlap"
                );
                if vt >= start - 4 {
                    ensure!(
                        vt > end && matches!(vt - end, 1062 | 1252 | 1282 | 1308),
                        "unsupported H90 vtable"
                    );
                    let relocation = dist.checked_sub(delta).context("H90 vtable overflow")?;
                    output[table..table + 4].copy_from_slice(&relocation.to_le_bytes());
                }
            }
        }
    }
    Ok(output)
}

/// Apply numeric changes by native key to a new in-memory program. Only
/// changed controls are rounded to the H90's observed float32 precision.
pub fn render(input: &[u8], changes: &BTreeMap<String, f64>) -> Result<Vec<u8>> {
    let mut expected = parse(input)?;
    ensure!(is_room(&expected), "expected Room v3 in A and Default in B");
    let buf = Buffer(input);
    let pos = payload(&buf)?;
    // parse() already checked the vector and its NUL terminator.
    let start = pos + 4;
    let end = start + buf.number(pos)? - 1;
    let original = &input[start..end];
    let mut raw = String::from_utf8(STANDARD.decode(original)?)?;
    let fields = expected
        .algorithm_data
        .get_mut(&'A')
        .context("missing Room payload")?;
    for (key, &value) in changes {
        let spec = field(key).context("unsupported Room control")?;
        let current = fields
            .get(key)
            .and_then(|v| v.as_f64())
            .context("missing numeric Room control")?;
        let range = spec.min..=spec.max;
        ensure!(
            range.contains(&value) && range.contains(&current),
            "Room {key} outside supported range"
        );
        let rounded = f64::from(value as f32);
        if current as f32 != rounded as f32 {
            replace(&mut raw, key, rounded)?;
            // Compare at the JSON decoder's precision, including rounding of
            // long decimal literals formatted from single-precision values.
            fields.insert(
                key.clone(),
                serde_json::from_str(&serde_json::to_string(&rounded)?)?,
            );
        }
    }
    let encoded = STANDARD.encode(raw);
    if encoded.as_bytes() == original {
        return Ok(input.to_vec());
    }
    let output = shift_a(&buf, start, end, encoded.as_bytes(), false)?;
    let result = parse(&output)?;
    ensure!(
        result.name == expected.name
            && result.preset_labels == expected.preset_labels
            && result.algorithm_data == expected.algorithm_data,
        "unexpected H90 edit differences"
    );
    let restored = shift_a(
        &Buffer(&output),
        start,
        start + encoded.len(),
        original,
        false,
    )?;
    ensure!(restored == input, "Room relocation was not reversible");
    Ok(output)
}
