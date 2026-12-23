//! Serialization for one bound import. Only the guarded delivery adapter
//! can hand a request to an external transport. No frame export or MCP.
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
    extract(frame, expected_list, expected_slot, Wrapper::Shared)
}

enum Wrapper {
    Shared,
    Init,
}

pub(super) fn encode_init(list: &str, slot: u8, native: &[u8]) -> Result<Vec<u8>> {
    let entry = super::Entry::decode(native.into())?;
    ensure!(
        entry.blank && super::builder::empty(&entry.ids)? == native,
        "expected a canonical H90 INIT"
    );
    ensure!(
        (1..=99).contains(&slot) && wire::canonical_id(list),
        "invalid H90 destination"
    );
    let mut out = ZlibEncoder::new(Vec::new(), Compression::default());
    out.write_all(&super::builder::init_import(list, slot, native)?)?;
    let frame = wire::frame_body(3, IMPORT, out.finish()?);
    ensure!(
        decode_init(&frame, list, slot)? == native,
        "H90 INIT import failed round trip"
    );
    Ok(frame)
}

pub(super) fn decode_init(frame: &[u8], list: &str, slot: u8) -> Result<Vec<u8>> {
    extract(frame, list, slot, Wrapper::Init)
}

fn extract(
    frame: &[u8],
    expected_list: &str,
    expected_slot: u8,
    wrapper: Wrapper,
) -> Result<Vec<u8>> {
    let mut budget = 2 * 1024 * 1024;
    let (kind, bytes) = wire::decode(frame, &mut budget)?;
    ensure!(
        kind == IMPORT && frame[4] == 3,
        "expected compressed H90 import"
    );
    let b = Buffer(&bytes);
    let root = b.follow(0)?;
    let (extent, position) = match wrapper {
        Wrapper::Shared => (12, WRAPPER),
        // Two alignment bytes and the wrapper's own ten-byte vtable.
        Wrapper::Init => (14, WRAPPER + 12),
    };
    ensure!(
        root == 12 && b.has_shape(root, &[8, extent, 7, 8])? && b.byte(root, 0)? == IMPORT,
        "invalid H90 request header"
    );
    let table = b.required(root, 1)?;
    ensure!(
        table == position && b.has_shape(table, &LAYOUT)?,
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
        start == position + 12
            && end > start
            && end + 44 == bytes.len()
            && bytes.ends_with(&[0; 4]),
        "invalid H90 import bounds"
    );
    let native = &bytes[start..end];
    let shared = table as i64 - i64::from(i32::from_le_bytes(b.read(table)?));
    let header = match wrapper {
        Wrapper::Shared => start + general_header(native)?,
        Wrapper::Init => {
            ensure!(
                bytes.get(WRAPPER..WRAPPER + 2) == Some(&[0, 0][..]),
                "invalid INIT alignment"
            );
            position - LAYOUT.len() * 2
        }
    };
    ensure!(
        usize::try_from(shared)? == header,
        "unexpected H90 import header"
    );
    Ok(native.to_vec())
}

impl super::Playlist {
    /// Independently check a recorded import against its native input and
    /// playlist. Deflate streams can differ. Compare every byte *inside*
    /// compression as well as verifying both H90 checksums and headers.
    /// This has no stage, permit or transport path, even for an empty slot.
    pub fn audit_request(
        &self,
        slot: u8,
        native: &[u8],
        recorded: &[u8],
    ) -> Result<serde_json::Value> {
        let data = decode(recorded, &self.list, slot)?;
        ensure!(
            native == data,
            "recorded H90 import and native input disagree"
        );
        let item = super::Entry::decode(data.into())?;
        self.catalog.check(&item.ids, item.codes)?;
        let encoded = encode(&self.list, slot, native)?;
        let mut budget = crate::MAX_INPUT_BYTES;
        let (_, expected) = wire::decode(recorded, &mut budget)?;
        let (_, observed) = wire::decode(&encoded, &mut budget)?;
        ensure!(
            expected == observed,
            "H90 import wrapper differs from the recording"
        );
        Ok(serde_json::json!({
            "format":"rigzen.h90-request-audit","version":1,"slot":slot,"offline_only":true,
            "native_bytes_match":true,"decoded_envelope_matches":true,"checksum_verified":true,
            "identical_compressed_frame":recorded==encoded,"decoded_length":observed.len(),
            "recorded_length":recorded.len(),"encoded_length":encoded.len(),
            "input_sha256":crate::digest(native),"recording_sha256":crate::digest(recorded),
            "device_write_allowed":false,"device_delivery_verified":false,"save_verified":false
        }))
    }
}

// A slot change describes a transition, not a durable save or a recall.
// Accept exactly one message and verify it against an independently read
// playlist, including the old identity of the (possibly shared) INIT.
pub(super) fn check_response(
    frame: &[u8],
    list: &str,
    slot: u8,
    old: &super::Entry,
    saved: &super::Entry,
) -> Result<()> {
    let mut budget = 4096;
    ensure!(frame.len() <= 8192, "H90 response too large");
    let (kind, data) = wire::decode(frame, &mut budget)?;
    ensure!(
        kind == 0x3e && frame[4] == 3,
        "expected one compressed H90 slot change"
    );
    let b = Buffer(&data);
    let root = b.follow(0)?;
    let payload = b.required(root, 1)?;
    let row = b.required(payload, 1)?;
    let row_shape: &[u16] = if slot == 1 {
        &[14, 24, 4, 8, 12, 16, 20]
    } else {
        &[16, 28, 4, 8, 12, 16, 20, 24]
    };
    ensure!(
        root == 12
            && b.byte(root, 0)? == kind
            && b.has_shape(root, &[8, 12, 7, 8])?
            && b.has_shape(payload, &[8, 12, 4, 8])?
            && b.has_shape(row, row_shape)?,
        "unrecognized H90 slot change layout"
    );
    ensure!(
        b.text(payload, 0)? == old.ids.program
            && old.ids.program != saved.ids.program
            && b.uint(row, 5)?.checked_add(1) == Some(u32::from(slot))
            && b.text(row, 0)? == saved.ids.program
            && b.name(row)? == saved.name
            && b.text(row, 2)? == saved.ids.references[0]
            && b.text(row, 3)? == saved.ids.references[1]
            && b.text(row, 4)? == list,
        "H90 response does not match the destination transition"
    );
    ensure!(
        data == super::builder::slot_change(&old.ids.program, list, slot, &saved.ids, &saved.name)?,
        "unexpected data in H90 slot change"
    );
    Ok(())
}

pub(super) fn simulated_response(
    list: &str,
    slot: u8,
    old: &super::Entry,
    saved: &super::Entry,
) -> Result<Vec<u8>> {
    let data = super::builder::slot_change(&old.ids.program, list, slot, &saved.ids, &saved.name)?;
    let mut out = ZlibEncoder::new(Vec::new(), Compression::default());
    out.write_all(&data)?;
    Ok(wire::frame_body(3, 0x3e, out.finish()?))
}
