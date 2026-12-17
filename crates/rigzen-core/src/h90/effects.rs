//! Native Spring and Rotary+Spring program controls. No routing or assignment edits.
use super::{
    Buffer, Program,
    edit::{Field, checked_displacement, replace, shift_a},
    parse,
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::collections::{BTreeMap, BTreeSet};

use super::edit::Fields;
pub const SPRING: Fields = Fields("Spring");
pub const ROTARY: Fields = Fields("Rotary");

pub type AddressedField = ((char, &'static str), &'static Field);

pub fn valid(field: &Field, value: f64) -> bool {
    if !(field.min..=field.max).contains(&value) {
        return false;
    }
    (!field.integer || value.fract() == 0.)
        && (field.choices.is_empty() || field.choices.contains(&value))
}

pub fn fields(program: &Program) -> Result<Vec<AddressedField>> {
    super::models::BOOK
        .program(program)
        .filter(|s| s.recipe != crate::recipe::Layout::RoomV3)
        .context("unsupported H90 effect layout")?
        .fields(program)
}

fn span(buf: &Buffer<'_>, side: char) -> Result<(usize, usize)> {
    let block = buf.required(16, if side == 'A' { 2 } else { 3 })?;
    let payload = buf.required(block, 0)?;
    let size = buf.number(payload)?;
    buf.slice(payload + 4, size)?;
    ensure!(size > 1, "invalid effect payload");
    Ok((payload + 4, payload + 4 + size - 1))
}

// In the observed dual-effect layout B precedes A. A's entire block and
// all trailing metadata move together. B references A's shared vtables.
fn shift_b(buf: &Buffer<'_>, start: usize, end: usize, encoded: &[u8]) -> Result<Vec<u8>> {
    let (a_start, a_end) = span(buf, 'A')?;
    let a = buf.required(16, 2)?;
    let b = buf.required(16, 3)?;
    ensure!(
        start == 372
            && b == 36
            && a == end + 16
            && matches!(a_start.checked_sub(a), Some(356 | 424))
            && buf.0.len() - a_end == 1964,
        "unsupported paired layout"
    );
    let delta = i32::try_from(encoded.len())? - i32::try_from(end - start)?;
    let mut output = buf.0[..start].to_vec();
    output.extend(encoded);
    output.extend_from_slice(&buf.0[end..]);
    output[start - 4..start].copy_from_slice(&u32::try_from(encoded.len() + 1)?.to_le_bytes());
    for (index, target) in [(0, a_end + 1384), (1, a_end + 12), (2, a)] {
        let pos = buf
            .field_pos(16, index, 4)?
            .context("missing effect pointer")?;
        ensure!(
            pos == 20 + 4 * index && buf.follow(pos)? == target,
            "unexpected paired root layout"
        );
        let offset = u32::try_from(target - pos)?
            .checked_add_signed(delta)
            .context("invalid effect delta")?;
        output[pos..pos + 4].copy_from_slice(&offset.to_le_bytes());
    }
    let mut visited = BTreeSet::new();
    let mut relocate = |table, expected| -> Result<()> {
        let (vt, distance) = checked_displacement(buf, table, start - 4)?;
        ensure!(
            table >= b && visited.insert(table) && vt == expected,
            "unknown cross-side vtable"
        );
        let shifted = distance
            .checked_sub(delta)
            .context("effect relocation overflow")?;
        output[table..table + 4].copy_from_slice(&shifted.to_le_bytes());
        Ok(())
    };
    relocate(b, end + 2)?;
    let mappings = buf.required(b, 4)?;
    ensure!(
        mappings == 52 && buf.number(mappings)? == 2,
        "unknown B assignments"
    );
    for (i, pos) in [(1, 128), (2, 64)] {
        ensure!(
            buf.follow(mappings + i * 4)? == pos,
            "unexpected mapping location"
        );
        let target = if a_start == a + 356 { a + 90 } else { a + 158 };
        ensure!(
            buf.slice(target, 10)? == [10, 0, 44, 0, 4, 0, 8, 0, 12, 0],
            "unsupported B assignment layout"
        );
        relocate(pos, target)?;
    }
    let props = buf.required(b, 1)?;
    ensure!(
        props == 192 && buf.number(props)? == 7,
        "unexpected B property vector"
    );
    for i in 1..=7 {
        let prop = buf.follow(props + i * 4)?;
        relocate(prop, if i == 1 { a_start - 30 } else { a_end + 1282 })?;
        relocate(
            buf.required(prop, 2)?,
            if i <= 5 { a_end + 1252 } else { a_end + 1062 },
        )?;
    }
    Ok(output)
}

fn splice(data: &[u8], side: char, pair: bool, encoded: &[u8]) -> Result<Vec<u8>> {
    let buf = Buffer(data);
    let (start, end) = span(&buf, side)?;
    if side == 'A' {
        shift_a(&buf, start, end, encoded, pair)
    } else {
        shift_b(&buf, start, end, encoded)
    }
}

/// Use side-qualified keys, for example A.rspd and B.mmix.
pub fn render(input: &[u8], changes: &BTreeMap<String, f64>) -> Result<Vec<u8>> {
    let mut expected = parse(input)?;
    let specs = fields(&expected)?;
    ensure!(Buffer(input).follow(0)? == 16, "unsupported native root");
    let pair = expected.algorithm_data.contains_key(&'B');
    let mut pending = BTreeMap::<char, Vec<(&str, f64)>>::new();
    for (path, &value) in changes {
        let &((side, key), spec) = specs
            .iter()
            .find(|((s, k), _)| format!("{s}.{k}") == *path)
            .context("unknown H90 effect control")?;
        ensure!(valid(spec, value), "unsupported {path} value");
        let alg = expected
            .algorithm_data
            .get_mut(&side)
            .context("missing effect")?;
        let old = alg[key].as_f64().context("missing numeric control")?;
        if old as f32 != value as f32 {
            let rounded = f64::from(value as f32);
            pending.entry(side).or_default().push((key, rounded));
            alg.insert(
                key.into(),
                serde_json::from_str(&serde_json::to_string(&rounded)?)?,
            );
        }
    }
    let mut data = input.to_vec();
    for (side, edits) in pending {
        let (start, end) = span(&Buffer(&data), side)?;
        let original = &data[start..end];
        let mut raw = String::from_utf8(STANDARD.decode(original)?)?;
        for (key, v) in edits {
            replace(&mut raw, key, v)?;
        }
        let updated = splice(&data, side, pair, STANDARD.encode(raw).as_bytes())?;
        parse(&updated)?;
        ensure!(
            splice(&updated, side, pair, original)? == data,
            "irreversible native effect splice"
        );
        data = updated;
    }
    let result = parse(&data)?;
    ensure!(
        result.name == expected.name
            && result.preset_labels == expected.preset_labels
            && result.algorithm_data == expected.algorithm_data,
        "unexpected H90 effect differences"
    );
    Ok(data)
}
