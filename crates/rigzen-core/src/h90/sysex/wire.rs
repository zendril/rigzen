//! H90 reply envelope and read-only query constants.

use anyhow::{Result, ensure};
use flate2::{Decompress, FlushDecompress, Status};

const PREFIX: &[u8] = &[0xf0, 0x1c, 0x77, 0];
const MAX_BODY: usize = 2 * 1024 * 1024;
const MAX_FRAME: usize = 9 + (MAX_BODY * 8).div_ceil(7);

// Only the two observed empty-table queries. No generic SysEx sender.
pub(super) const QUERY_LIST: &[u8] = &[
    0xf0, 0x1c, 0x77, 0x00, 0x01, 0x69, 0x00, 0x27, 0x0c, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x06,
    0x00, 0x0e, 0x00, 0x40, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x60, 0x09, 0x04,
    0x00, 0x00, 0x00, 0x20, 0x00, 0x00, 0x01, 0x00, 0x04, 0x00, 0x00, 0x00, 0x00, 0xf7,
];
pub(super) const QUERY_CURRENT: &[u8] = &[
    0xf0, 0x1c, 0x77, 0x00, 0x01, 0x60, 0x00, 0x14, 0x0c, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x06,
    0x00, 0x0e, 0x00, 0x40, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05, 0x04,
    0x00, 0x00, 0x00, 0x20, 0x00, 0x00, 0x01, 0x00, 0x04, 0x00, 0x00, 0x00, 0x00, 0xf7,
];

/// Assemble exactly one SysEx frame from MIDI chunks. Discard on error or timeout.
/// This only frames bytes. Pass the result to the protocol reader for validation.
#[derive(Default)]
pub struct ReplyBuffer {
    frame: Vec<u8>,
    complete: bool,
}

impl ReplyBuffer {
    pub fn push(&mut self, chunk: &[u8]) -> Result<Option<Vec<u8>>> {
        ensure!(!self.complete && !chunk.is_empty(), "extraneous H90 input");
        ensure!(
            chunk.len() <= MAX_FRAME - self.frame.len(),
            "oversized H90 frame"
        );
        for (index, &b) in chunk.iter().enumerate() {
            let pos = self.frame.len();
            if pos < PREFIX.len() {
                ensure!(b == PREFIX[pos], "wrong H90 prefix");
            } else if b == 0xf7 {
                ensure!(
                    index + 1 == chunk.len() && pos >= 10,
                    "short or duplicate H90 frame"
                );
                self.complete = true;
            } else {
                ensure!(b < 128, "unexpected MIDI status inside H90 frame");
            }
            self.frame.push(b);
        }
        Ok(self.complete.then(|| std::mem::take(&mut self.frame)))
    }
}

fn unpack(data: &[u8]) -> Result<Vec<u8>> {
    // Contiguous little-endian bitstream, not a separate bank of high bits.
    let mut bytes = Vec::with_capacity(data.len() * 7 / 8);
    let mut bits = 0;
    let mut acc = 0u16;
    for &b in data {
        acc |= u16::from(b) << bits;
        bits += 7;
        if bits >= 8 {
            bytes.push(acc as u8);
            bits -= 8;
            acc >>= 8;
        }
    }
    ensure!(bits < 7 && acc == 0, "noncanonical H90 padding");
    Ok(bytes)
}

fn inflate(bytes: &[u8], limit: usize) -> Result<Vec<u8>> {
    let mut decoder = Decompress::new(true);
    let mut body = Vec::new();
    let mut scratch = [0; 8192];
    loop {
        let consumed = decoder.total_in() as usize;
        let status = decoder.decompress(&bytes[consumed..], &mut scratch, FlushDecompress::None)?;
        let produced = decoder.total_out() as usize;
        ensure!(produced <= limit, "excessive H90 decompressed size");
        let len = produced - body.len();
        body.extend_from_slice(&scratch[..len]);
        if status == Status::StreamEnd {
            ensure!(
                decoder.total_in() as usize == bytes.len(),
                "trailing data after H90 zlib body"
            );
            return Ok(body);
        }
        ensure!(
            len > 0 || decoder.total_in() as usize > consumed,
            "incomplete H90 zlib body"
        );
    }
}

pub(in crate::h90) fn decode(frame: &[u8], budget: &mut usize) -> Result<(u8, Vec<u8>)> {
    ensure!(
        (11..=MAX_FRAME).contains(&frame.len())
            && frame.starts_with(PREFIX)
            && frame.last() == Some(&0xf7),
        "unknown or incomplete H90 frame"
    );
    let data = &frame[4..frame.len() - 1];
    ensure!(
        matches!(data[0], 1 | 3) && data[2] <= 1 && data.iter().all(|v| *v < 128),
        "unknown H90 header or invalid SysEx data"
    );
    ensure!(
        frame.iter().map(|&x| u32::from(x)).sum::<u32>() % 128 == 0,
        "H90 checksum mismatch"
    );
    let mut body = unpack(&data[4..])?;
    if data[0] == 3 {
        body = inflate(&body, MAX_BODY.min(*budget))?;
    }
    ensure!(body.len() <= *budget, "H90 capture exceeds decode budget");
    *budget -= body.len();
    Ok((data[2] * 128 + data[3], body))
}
pub(in crate::h90) fn canonical_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(index, b)| match index {
            8 | 13 | 18 | 23 => b == b'-',
            _ => matches!(b,b'0'..=b'9'|b'a'..=b'f'),
        })
}

pub(in crate::h90) fn saved_query(id: &str) -> Vec<u8> {
    debug_assert!(canonical_id(id));
    let mut body = vec![
        12, 0, 0, 0, 8, 0, 14, 0, 7, 0, 8, 0, 8, 0, 0, 0, 0, 0, 0, 0x2e, 12, 0, 0, 0, 0, 0, 6, 0,
        8, 0, 4, 0, 6, 0, 0, 0, 4, 0, 0, 0, 36, 0, 0, 0,
    ];
    body.extend(id.as_bytes());
    body.extend([0; 4]);
    frame_body(1, 0x2e, body)
}

// Both directions use a continuous, little-endian seven-bit stream.
pub(in crate::h90) fn frame_body(mode: u8, kind: u8, body: Vec<u8>) -> Vec<u8> {
    let mut frame = PREFIX.to_vec();
    frame.extend([mode, 0, kind >> 7, kind & 127]);
    let mut bits = 0;
    let mut acc = 0u16;
    for b in body {
        acc |= u16::from(b) << bits;
        bits += 8;
        while bits >= 7 {
            frame.push((acc & 127) as u8);
            acc >>= 7;
            bits -= 7;
        }
    }
    if bits != 0 {
        frame.push(acc as u8);
    }
    frame.push(0xf7);
    frame[5] = frame.iter().fold(0u8, |a, &b| a.wrapping_sub(b)) & 127;
    frame
}
