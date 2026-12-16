//! Serialization for a single, already bound, offline import. This module
//! has no transport and never exposes a frame to CLI or MCP callers.
use super::super::{Buffer, sysex::wire};
use anyhow::{Context, Result, ensure};
use flate2::{Compression, write::ZlibEncoder};
use std::io::Write;

const IMPORT: u8 = 0x41;
const NATIVE_START: usize = 36;
const WRAPPER: usize = 24;
const LAYOUT: [u16; 5] = [10, 16, 4, 8, 12];

fn general_header(data: &[u8]) -> Result<usize> {
    let b = Buffer(data);
    let t = b.required(b.follow(0)?, 1)?;
    ensure!(b.has_shape(t, &LAYOUT)?, "unsupported H90 import layout");
    let displacement = i32::from_le_bytes(b.read(t)?);
    Ok(usize::try_from(t as i64 - i64::from(displacement))?)
}

pub(super) fn encode(list: &str, slot: u8, native: &[u8]) -> Result<Vec<u8>> {
    ensure!(
        (1..=99).contains(&slot) && wire::canonical_id(list),
        "invalid H90 destination"
    );
    ensure!(
        native.len() <= 1024 * 1024 && native.len().is_multiple_of(4),
        "invalid native program length"
    );
    // The wrapper shares the embedded general-settings vtable. Compute its
    // signed displacement from the actual object, never a byte search.
    let header = general_header(native)? + NATIVE_START;
    let mut out = ZlibEncoder::new(Vec::new(), Compression::default());
    out.write_all(&12_u32.to_le_bytes())?;
    for n in [8_u16, 12, 7, 8] {
        out.write_all(&n.to_le_bytes())?;
    }
    out.write_all(&8_i32.to_le_bytes())?;
    out.write_all(&[0, 0, 0, IMPORT])?;
    out.write_all(&4_u32.to_le_bytes())?;
    out.write_all(&(WRAPPER as i32 - i32::try_from(header)?).to_le_bytes())?;
    out.write_all(&u32::try_from(native.len() + 8)?.to_le_bytes())?;
    out.write_all(&u32::from(slot - 1).to_le_bytes())?;
    out.write_all(native)?;
    out.write_all(&36_u32.to_le_bytes())?;
    out.write_all(list.as_bytes())?;
    out.write_all(&[0; 4])?;
    let frame = wire::frame_body(3, IMPORT, out.finish()?);
    let recovered = decode(&frame, list, slot)?;
    ensure!(native == recovered, "H90 import failed round trip");
    Ok(frame)
}

pub(super) fn decode(frame: &[u8], expected_list: &str, expected_slot: u8) -> Result<Vec<u8>> {
    let mut budget = 2 * 1024 * 1024;
    let (kind, bytes) = wire::decode(frame, &mut budget)?;
    ensure!(
        kind == IMPORT && frame[4] == 3,
        "expected compressed H90 import"
    );
    let b = Buffer(&bytes);
    let root = b.follow(0)?;
    ensure!(
        root == 12 && b.has_shape(root, &[8, 12, 7, 8])? && b.byte(root, 0)? == IMPORT,
        "invalid H90 request header"
    );
    let table = b.required(root, 1)?;
    ensure!(
        table == WRAPPER && b.has_shape(table, &LAYOUT)?,
        "invalid H90 import wrapper"
    );
    ensure!(
        b.text(table, 0)? == expected_list
            && (1..=99).contains(&expected_slot)
            && b.uint(table, 1)? == u32::from(expected_slot - 1),
        "H90 import destination changed"
    );
    let start = b
        .field_pos(table, 2, 4)?
        .context("missing embedded H90 program")?;
    let end = b.required(table, 0)?;
    ensure!(
        start == NATIVE_START && end > start && end + 44 == bytes.len() && bytes.ends_with(&[0; 4]),
        "invalid H90 import bounds"
    );
    let native = &bytes[start..end];
    let shared = table as i64 - i64::from(i32::from_le_bytes(b.read(table)?));
    ensure!(
        usize::try_from(shared)? == start + general_header(native)?,
        "unexpected shared header"
    );
    Ok(native.to_vec())
}
