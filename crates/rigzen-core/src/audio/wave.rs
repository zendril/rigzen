//! A bounded subset of RIFF/WAVE. Never allocate based on a declared chunk size alone.
use super::{MAX_WAV_BYTES, RATE};
use anyhow::{Context, Result, ensure};

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap())
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

pub(super) fn decode(wav: &[u8], channels: u16) -> Result<Vec<f32>> {
    ensure!(
        (12..=MAX_WAV_BYTES).contains(&wav.len())
            && &wav[..4] == b"RIFF"
            && &wav[8..12] == b"WAVE"
            && u32_at(wav, 4) as usize == wav.len() - 8,
        "expected a complete, bounded RIFF WAV"
    );
    let mut chunks = &wav[12..];
    let (mut format, mut audio) = (None, None);
    while !chunks.is_empty() {
        ensure!(chunks.len() >= 8, "short WAV chunk");
        let size = u32_at(chunks, 4) as usize;
        let tag = &chunks[..4];
        chunks = &chunks[8..];
        ensure!(size <= chunks.len(), "truncated WAV chunk");
        let (body, rest) = chunks.split_at(size);
        match tag {
            b"fmt " => ensure!(format.replace(body).is_none(), "duplicate WAV format"),
            b"data" => ensure!(audio.replace(body).is_none(), "duplicate WAV data"),
            _ => {}
        }
        // Some writers omit the pad byte after the very last sample.
        chunks = if size % 2 == 1 && !rest.is_empty() {
            &rest[1..]
        } else {
            rest
        };
    }
    let fmt = format.context("missing WAV format")?;
    let data = audio.context("missing WAV data")?;
    ensure!(fmt.len() >= 16, "short WAV format");
    let bits = u16_at(fmt, 14);
    let mut encoding = u16_at(fmt, 0);
    if encoding == 0xfffe {
        ensure!(
            fmt.len() >= 40
                && u16_at(fmt, 16) == 22
                && u16_at(fmt, 18) == bits
                && fmt[26..40] == [0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113],
            "unsupported extensible WAV"
        );
        encoding = u16_at(fmt, 24);
    }
    ensure!(
        matches!((encoding, bits), (1, 16 | 24 | 32) | (3, 32)),
        "expected PCM16/24/32 or float32 WAV"
    );
    let stride = channels * (bits / 8);
    ensure!(
        u16_at(fmt, 2) == channels && u32_at(fmt, 4) == RATE as u32,
        "expected {channels} channel(s) at 48000 Hz"
    );
    ensure!(
        u16_at(fmt, 12) == stride
            && u32_at(fmt, 8) == u32::from(stride) * RATE as u32
            && !data.is_empty()
            && data.len().is_multiple_of(stride.into()),
        "invalid WAV frame layout"
    );
    let mut samples = Vec::with_capacity(data.len() / usize::from(bits / 8));
    for b in data.chunks_exact(usize::from(bits / 8)) {
        let x = match (encoding, bits) {
            (3, 32) => f32::from_le_bytes(b.try_into().unwrap()),
            (_, 16) => i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0,
            (_, 24) => i32::from_le_bytes([0, b[0], b[1], b[2]]) as f32 / 2147483648.0,
            _ => i32::from_le_bytes(b.try_into().unwrap()) as f32 / 2147483648.0,
        };
        ensure!(
            x.is_finite() && x.abs() <= 1.0,
            "invalid or out-of-range WAV sample"
        );
        samples.push(x);
    }
    Ok(samples)
}

pub(super) fn encode(samples: &[f32], channels: u16) -> Vec<u8> {
    // Float32 preserves the driver's samples exactly, including full scale.
    let size = std::mem::size_of_val(samples) as u32;
    let stride = channels * 4;
    let mut out = Vec::with_capacity(56 + size as usize);
    out.extend(b"RIFF");
    out.extend((48 + size).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(3u16.to_le_bytes());
    out.extend(channels.to_le_bytes());
    out.extend((RATE as u32).to_le_bytes());
    out.extend((RATE as u32 * u32::from(stride)).to_le_bytes());
    out.extend(stride.to_le_bytes());
    out.extend(32u16.to_le_bytes());
    out.extend(b"fact");
    out.extend(4u32.to_le_bytes());
    out.extend((size / u32::from(stride)).to_le_bytes());
    out.extend(b"data");
    out.extend(size.to_le_bytes());
    for sample in samples {
        out.extend(sample.to_le_bytes());
    }
    out
}
