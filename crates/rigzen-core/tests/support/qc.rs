//! Minimal synthetic grid. Each caller supplies its own MIDI tables.
fn varint(mut n: u32) -> Vec<u8> {
    let mut result = Vec::new();
    while n >= 128 {
        result.push((n & 127) as u8 | 128);
        n >>= 7;
    }
    result.push(n as u8);
    result
}
pub fn value(field: u32, n: u32) -> Vec<u8> {
    [varint(field << 3), varint(n)].concat()
}
pub fn bytes(field: u32, data: &[u8]) -> Vec<u8> {
    [
        varint((field << 3) | 2),
        varint(data.len() as u32),
        data.to_vec(),
    ]
    .concat()
}

pub fn grid(gain: f32, count: usize) -> Vec<u8> {
    grid_with_static(gain, count, &[], false)
}

// A second Gain block with a static level, or an ambiguous scalar that
// normal protobuf decoding silently resolves using the last field.
pub fn grid_with_static(gain: f32, count: usize, levels: &[f32], duplicate: bool) -> Vec<u8> {
    grid_with_extra(gain, count, levels, duplicate, |_, _| None)
}

pub fn grid_with_extra(
    gain: f32,
    count: usize,
    levels: &[f32],
    duplicate: bool,
    extra: impl Fn(u8, u8) -> Option<Vec<u8>>,
) -> Vec<u8> {
    let mut preset = bytes(2, b"Example");
    preset.extend(value(7, 6));
    preset.extend(bytes(9, b"private-test-id"));
    for i in 0..8 {
        preset.extend(bytes(15, &[b'A' + i]))
    }
    for row in 0..4 {
        let mut chain = value(1, 1);
        let mut bypass = vec![];
        for column in 0..8 {
            let mut block = vec![];
            let mut flags = vec![];
            if let Some(extra_block) = extra(row, column) {
                block = extra_block;
                for _ in 0..8 {
                    flags.extend(bytes(1, &[]));
                }
            }
            if (row, column) == (3, 5) && !levels.is_empty() {
                block.extend(value(1, 16005));
                let mut param = Vec::new();
                for level in levels {
                    let mut scalar = vec![0x15];
                    scalar.extend(level.to_le_bytes());
                    if duplicate {
                        scalar.extend_from_within(..);
                    }
                    param.extend(bytes(5, &scalar));
                }
                block.extend(bytes(2, &param));
                for _ in 0..8 {
                    flags.extend(bytes(1, &[]));
                }
            }
            if (row, column) == (3, 6) {
                block.extend(value(1, 16005));
                let mut param = value(4, 1);
                for i in 0..count {
                    let mut scalar = vec![0x15]; // field 2, fixed32
                    let n = if i == 7 { gain } else { 0.5 };
                    scalar.extend(n.to_le_bytes());
                    param.extend(bytes(5, &scalar));
                    flags.extend(bytes(1, &value(1, u32::from(i == 5))));
                }
                block.extend(bytes(2, &param));
            }
            chain.extend(bytes(5, &block));
            bypass.extend(bytes(1, &flags));
        }
        if row == 2 {
            let mut lane = value(1, 90001);
            lane.extend(bytes(2, &bytes(5, &bytes(3, b"unknown-selector"))));
            lane.extend(bytes(2, &bytes(5, &value(1, 0))));
            chain.extend(bytes(8, &lane));
        }
        preset.extend(bytes(11, &chain));
        preset.extend(bytes(18, &bypass));
    }
    preset
}
