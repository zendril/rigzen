//! On unnamed working grids the QC can reorder the protobuf map of
//! explicit primary latch modes between consecutive reads. Compare that
//! one contiguous run as a set. Keep both captures and all hashes raw.
use crate::qc::{edit, preset::Preset};
use prost::Message;

pub(super) fn same(a: &[u8], b: &[u8]) -> bool {
    a == b || (a.len() == b.len() && parts(a).is_some_and(|x| parts(b) == Some(x)))
}

// Do not deserialize and reserialize the whole preset for equality. That
// would erase unknown fields, duplicate keys and encoding differences.
fn parts(grid: &[u8]) -> Option<(&[u8], u8, &[u8])> {
    let mut start = None;
    let mut previous = 0;
    let mut end = 0;
    let mut keys = 0u8;
    for f in edit::fields(grid, 0..grid.len()).ok()? {
        if f.tag == 35 {
            let [0x9a, 2, 4, 8, key @ 0..=7, 16, 0] = grid[previous..f.body.end] else {
                return None;
            };
            if keys & (1 << key) != 0 || start.is_some() && previous != end {
                return None;
            }
            keys |= 1 << key;
            start.get_or_insert(previous);
            end = f.body.end;
        }
        previous = f.body.end;
    }
    if keys.count_ones() < 2 {
        return None;
    }
    let p = Preset::decode(grid).ok()?;
    if !p.name.is_empty()
        || !p.stomp_labels.is_empty()
        || !p.single_stomp_labels.is_empty()
        || !p.legacy_stomp_mode_stomp_data.is_empty()
        || p.stomp_mode_assignments.len() != keys.count_ones() as usize
    {
        return None;
    }
    let mut matched = 0u8;
    let mut cells = 0u32;
    for m in p.stomp_mode_assignments {
        if m.kind != Some(0) || m.row >= 4 || m.column >= 8 || m.stomp_index >= 8 {
            return None;
        }
        matched |= 1 << m.stomp_index;
        cells |= 1 << (8 * m.row + m.column);
    }
    (matched == keys && cells.count_ones() == keys.count_ones()).then_some((
        &grid[..start?],
        keys,
        &grid[end..],
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::qc::preset::Stomp;
    fn fields(keys: &[u8]) -> Vec<u8> {
        keys.iter()
            .flat_map(|&k| [0x9a, 2, 4, 8, k, 16, 0])
            .collect()
    }
    fn preset() -> Preset {
        let mut p = Preset::default();
        for k in [0, 2, 3] {
            p.stomp_mode_assignments.push(Stomp {
                column: k,
                row: 1,
                stomp_index: k,
                kind: Some(0),
            });
        }
        p
    }
    fn grid(p: &Preset, k: &[u8]) -> Vec<u8> {
        [p.encode_to_vec(), fields(k), vec![0xa0, 2, 1]].concat()
    }
    #[test]
    fn only_complete_latch_map_order_may_change() {
        let p = preset();
        let a = grid(&p, &[0, 2, 3]);
        let b = grid(&p, &[2, 3, 0]);
        assert_ne!(a, b);
        assert!(same(&a, &b) && same(&b, &a));
        // Every one-byte change to the permuted input must still fail.
        for i in 0..b.len() {
            let mut changed = b.clone();
            changed[i] ^= 1;
            assert!(!same(&a, &changed), "accepted change at {i}");
        }
        for k in [&[1, 2, 3][..], &[2, 2, 3], &[0, 3]] {
            assert!(!same(&a, &grid(&p, k)))
        }
        for bad in 0..7 {
            let mut p = preset();
            match bad {
                0 => p.name = "Other".into(),
                1 => p.stomp_mode_assignments[0].kind = Some(1),
                2 => p.stomp_mode_assignments[0].column = 2,
                3 => p.stomp_mode_assignments[0].stomp_index = 2,
                4 => {
                    p.stomp_labels.insert(0, "Label".into());
                }
                5 => p.stomp_mode_assignments[0].row = 4,
                _ => p.stomp_mode_assignments[0].stomp_index = 8,
            }
            assert!(!same(&grid(&p, &[0, 2, 3]), &grid(&p, &[3, 2, 0])));
        }
    }
    #[test]
    fn ambiguous_or_noncanonical_map_is_never_reordered() {
        let p = preset();
        for kind in 0..6 {
            let bad = |keys: &[u8]| {
                let mut a = fields(keys);
                match kind {
                    0 => a[6] = 1,
                    1 => a[3] = 24,
                    2 => {
                        a.splice(7..7, [0xa0, 2, 1]);
                    }
                    3 => {
                        a.splice(2..3, [0x84, 0]);
                    }
                    4 => a.extend(fields(&[2])),
                    _ => a.extend([0x9a, 2, 4]),
                }
                [p.encode_to_vec(), a].concat()
            };
            assert!(!same(&bad(&[0, 2, 3]), &bad(&[0, 3, 2])));
        }
    }
}
