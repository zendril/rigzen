//! Bounded H90 side A Mix entry. Compare the complete working payload below
//! the optional edit marker, allowing changes only to three derived fields.
use super::{Buffer, wire};
use crate::{check_size, digest};
use anyhow::{Context, Result, ensure};
use flate2::{Compression, write::ZlibEncoder};
use std::{collections::BTreeMap, io::Write};

const EDIT: u8 = 0x18;
const PROPERTIES: u8 = 0x19;
const MARKED: u8 = 0x34;
pub(in crate::h90) const ROW: [u32; 3] = [0, 6, 0];

fn address(b: &Buffer<'_>, row: usize) -> Result<[u32; 3]> {
    Ok([
        b.byte(row, 0)?.into(),
        b.byte(row, 1)?.into(),
        b.uint(row, 2)?,
    ])
}

fn checked(frame: &[u8], desired: u8) -> Result<String> {
    let mut budget = 512;
    let (kind, bytes) = wire::decode(frame, &mut budget)?;
    ensure!(
        kind == EDIT && frame[4] == 3 && crate::h90::models::BOOK.working_mix(f64::from(desired)),
        "invalid H90 edit type or level"
    );
    let b = Buffer(&bytes);
    let root = b.follow(0)?;
    let payload = b.payload(EDIT)?;
    let row = b.required(payload, 0)?;
    let property = b.tables(row, 3, 1)?[0];
    let value = b.required(property, 2)?;
    ensure!(
        bytes.len() == 116
            && root == 12
            && b.has_shape(root, &[8, 12, 7, 8])?
            && b.has_shape(payload, &[6, 8, 4])?
            && b.has_shape(row, &[12, 12, 0, 7, 0, 8])?
            && b.has_shape(property, &[10, 18, 8, 7, 12])?
            && b.has_shape(value, &[6, 8, 4])?
            && address(&b, row)? == ROW
            && b.uint(property, 0)? == 2
            && b.byte(property, 1)? == 2
            && b.text(value, 0)? == desired.to_string(),
        "not a single side A Mix display property"
    );
    Ok(digest(&bytes))
}

pub(in crate::h90) fn encode(desired: u8) -> Result<(Vec<u8>, String)> {
    let mut out = ZlibEncoder::new(Vec::new(), Compression::default());
    out.write_all(&super::super::builder::a_mix_edit(desired)?)?;
    let frame = wire::frame_body(3, EDIT, out.finish()?);
    let id = checked(&frame, desired)?;
    Ok((frame, id))
}

struct Props<'a> {
    b: Buffer<'a>,
    fields: BTreeMap<i32, (u8, usize)>,
}
impl<'a> Props<'a> {
    fn read(b: &Buffer<'a>, row: usize) -> Result<Self> {
        let mut fields = BTreeMap::new();
        for p in b.tables(row, 3, 128)? {
            let key = b.uint(p, 0)? as i32;
            let value = (b.byte(p, 1)?, b.required(p, 2)?);
            ensure!(
                fields.insert(key, value).is_none(),
                "duplicate H90 property"
            );
        }
        Ok(Self {
            b: Buffer(b.0),
            fields,
        })
    }
    fn value(&self, key: i32, kind: u8) -> Result<usize> {
        let &(ty, cell) = self.fields.get(&key).context("missing H90 property")?;
        ensure!(ty == kind, "wrong H90 property type");
        Ok(cell)
    }
    fn float(&self, key: i32) -> Result<f32> {
        Ok(f32::from_bits(self.b.uint(self.value(key, 1)?, 0)?))
    }
    fn check(&self, percent: u8) -> Result<f32> {
        let raw = self.float(1)?;
        ensure!(
            self.float(0)? == f32::from(percent)
                && raw.is_finite()
                && (0.0..=1.).contains(&raw)
                && self.b.text(self.value(2, 2)?, 0)? == format!("{percent:3}"),
            "inconsistent side A Mix numeric value, position or display"
        );
        Ok(raw)
    }
}

pub(in crate::h90) struct Evidence {
    pub rest: String,
    pub position: f32,
}

/// The edit marker can move the program header. The four referenced
/// sections must have identical relative offsets and every byte below
/// that header must survive, including unknown properties and mappings.
pub(in crate::h90) fn evidence(bytes: &[u8], percent: u8) -> Result<Evidence> {
    let b = Buffer(bytes);
    let payload = b.payload(super::WORKING)?;
    let p = b.required(payload, 0)?;
    let marked = b.field_pos(p, 4, 1)?.is_some();
    let (shape, len): (&[u16], usize) = if marked {
        (&[14, 24, 8, 12, 16, 20, 7], 24)
    } else {
        (&[12, 20, 4, 8, 12, 16], 20)
    };
    ensure!(
        b.has_shape(b.follow(0)?, &[8, 12, 7, 8])?
            && (b.has_shape(payload, &[8, 12, 4, 8])? || b.has_shape(payload, &[8, 14, 4, 8])?)
            && b.has_shape(p, shape)?,
        "unsupported H90 working layout"
    );
    let start = p + len;
    let mut rest = bytes.to_vec();
    let mut offsets = Vec::new();
    for i in 0..4 {
        offsets.push(
            b.required(p, i)?
                .checked_sub(start)
                .context("unexpected working offset")?,
        );
    }
    let mut target = None;
    for row in b.tables(p, 1, 1024)? {
        if address(&b, row)? == ROW {
            ensure!(target.replace(row).is_none(), "ambiguous side A Mix row");
        }
    }
    let props = Props::read(&b, target.context("missing side A Mix")?)?;
    ensure!(
        props.float(-65535)? == 0.
            && props.float(-65534)? == 100.
            && b.uint(props.value(-65520, 3)?, 0)? == 31
            && (!props.fields.contains_key(&-65519) || b.uint(props.value(-65519, 3)?, 0)? == 1),
        "unverified H90 widget or range"
    );
    let position = props.check(percent)?;
    let mut slots = Vec::new();
    for i in 0..=2 {
        let (at, width) = if i == 2 {
            (b.required(props.value(2, 2)?, 0)? + 4, 3)
        } else {
            (
                b.field_pos(props.value(i, 1)?, 0, 4)?
                    .context("missing numeric field")?,
                4,
            )
        };
        slots.push(
            at.checked_sub(start)
                .context("unexpected parameter field")?,
        );
        rest.get_mut(at..at + width)
            .context("truncated parameter")?
            .fill(0);
    }
    let rest = digest(&serde_json::to_vec(&(
        offsets,
        slots,
        digest(&rest[start..]),
    ))?);
    Ok(Evidence { rest, position })
}

pub(in crate::h90) fn feedback(
    events: &[u8],
    w: &super::Working,
    percent: u8,
    position: f32,
) -> Result<()> {
    check_size(events)?;
    let mut budget = crate::MAX_INPUT_BYTES;
    let mut frames = events.split_inclusive(|b| *b == 0xf7);
    let (kind, properties) = wire::decode(
        frames.next().context("missing edit notification")?,
        &mut budget,
    )?;
    let (tag, marked) = wire::decode(frames.next().context("missing edit marker")?, &mut budget)?;
    ensure!(
        kind == PROPERTIES && tag == MARKED && frames.next().is_none(),
        "unexpected H90 edit notifications"
    );
    let b = Buffer(&marked);
    let p = b.payload(MARKED)?;
    ensure!(
        b.text(p, 0)? == w.id && b.uint(p, 1)? == w.slot - 1,
        "notification for another program"
    );
    let b = Buffer(&properties);
    let list = b.required(b.payload(PROPERTIES)?, 0)?;
    let mut seen = false;
    for row in b.tables(list, 0, 1024)? {
        let at = address(&b, row)?;
        if at == ROW {
            let props = Props::read(&b, row)?;
            ensure!(
                !seen && props.fields.len() == 3 && props.check(percent)? == position,
                "Mix event and independent working read disagree"
            );
            seen = true;
        } else {
            ensure!(at[1] != 6, "unexpected additional effect property");
        }
    }
    ensure!(seen, "missing H90 Mix event");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_text_property_only() -> Result<()> {
        for n in 1..=100 {
            let (mut f, _) = encode(n)?;
            assert!(checked(&f, n + 1).is_err());
            f[7] = 0x31;
            assert!(checked(&f, n).is_err());
        }
        assert!(encode(0).is_err());
        assert!(encode(101).is_err());
        Ok(())
    }
}
