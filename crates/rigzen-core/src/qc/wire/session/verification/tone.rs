//! Shared offline and connected executor for one isolated serial chain.
//! Every revision uses the same blocks and setting keys. The live sender
//! checks the actual whole buffer before and after each change.
use super::*;
use std::collections::BTreeMap;

pub(super) enum Change {
    Scalar(usize, f32),
    Bypass(u32, bool),
    File(u64, crate::qc::assets::Selector),
}

pub(super) fn exercise(
    inserted: &[u8],
    revisions: &[plan::Revision],
    mut send: impl FnMut(&[u8], u8, Change, &[u8], Value) -> Result<()>,
) -> Result<(Vec<u8>, Value)> {
    let mut grid = inserted.to_vec();
    let mut loaded = grid.clone();
    let mut selector_writes = 0;
    let mut original = BTreeMap::new();
    let mut masks = BTreeMap::new();
    let mut steps = Vec::new();
    // Bind every requested address to the actual insertion before editing.
    for (&col, t) in &revisions[0].blocks {
        for field in t.assets.iter().flat_map(|a| a.fields()) {
            compare::selector(inserted, col, &field, true)?;
        }
        if t.bypass.is_some() {
            masks.insert((col, t.id), compare::bypass(inserted, col, t.id)?.0);
        }
        for p in &t.probes {
            let (from, _) = compare::scalar_at(inserted, 2, col.into(), t.id, p.index, p.target)?;
            ensure!(
                p.measured_start.map_or_else(
                    || (from - p.expected).abs() <= 0.000002,
                    |observed| from.to_bits() == observed.to_bits()
                ),
                "unexpected insertion value for model {} control {}",
                t.id,
                p.key
            );
            original.insert((col, t.id, p.index), from);
        }
    }
    for rev in revisions {
        let mut changes = 0;
        for (&col, t) in &rev.blocks {
            for asset in &t.assets {
                let mut fields = asset.fields().into_iter();
                let field = fields.next().context("missing QC file key")?;
                let mut next = compare::selector(&grid, col, &field, false)?;
                if next == grid {
                    continue;
                }
                loaded = compare::selector(&loaded, col, &field, false)?;
                // One IR key update also changes the corresponding display
                // name on all scenes. Verify that exact side effect without
                // ever sending an independent label update.
                for companion in fields {
                    next = compare::selector(&next, col, &companion, false)?;
                    loaded = compare::selector(&loaded, col, &companion, false)?;
                }
                let intent = json!({"intent":"tone_file","definition":rev.id,"column":col,"model":t.id,
                    "index":field.index,"expected_grid":crate::digest(&next)});
                // Reserve a two-byte sequence for one-way file updates.
                // At most 32 revisions * 8 columns * 4 fields. Fresh reads
                // continue to use the independent timestamp-based counter.
                let seq = 128 + selector_writes;
                ensure!(seq < 16384, "too many QC file settings");
                send(&grid, col, Change::File(seq, field), &next, intent)?;
                grid = next;
                changes += 1;
                selector_writes += 1;
            }
            if let Some(target) = t.bypass {
                let (from, next) = compare::bypass(&grid, col, t.id)?;
                if from != target {
                    let intent = json!({"intent":"tone_bypass","definition":rev.id,"column":col,
                        "model":t.id,"target":target,"expected_grid":crate::digest(&next)});
                    send(&grid, col, Change::Bypass(t.id, target), &next, intent)?;
                    grid = next;
                    changes += 1;
                }
            }
            for p in &t.probes {
                let (from, next) =
                    compare::scalar_at(&grid, 2, col.into(), t.id, p.index, p.target)?;
                if next == grid {
                    continue;
                }
                let intent = json!({"intent":"tone_setting","definition":rev.id,"model":t.id,
                    "column":col,"control":p,"from_bits":from.to_bits(),"expected_grid":crate::digest(&next)});
                send(&grid, col, Change::Scalar(p.index, p.target), &next, intent)?;
                changes += 1;
                grid = next;
            }
        }
        // A second evaluation is read-only and must have no pending changes.
        for (&col, t) in &rev.blocks {
            for field in t.assets.iter().flat_map(|a| a.fields()) {
                ensure!(
                    compare::selector(&grid, col, &field, false)? == grid,
                    "QC file binding did not converge"
                );
            }
            if let Some(target) = t.bypass {
                ensure!(
                    compare::bypass(&grid, col, t.id)?.0 == target,
                    "QC bypass did not converge"
                );
            }
            for p in &t.probes {
                let (_, next) = compare::scalar_at(&grid, 2, col.into(), t.id, p.index, p.target)?;
                ensure!(next == grid, "QC tone did not converge");
            }
        }
        steps.push(
            json!({"definition_id":rev.id,"changes":changes,"replay_changes":0,
            "grid_sha256":crate::digest(&grid)}),
        );
    }
    let mut restored = 0;
    for ((col, id, index), value) in original {
        let (_, next) = compare::scalar_at(&grid, 2, col.into(), id, index, value)?;
        if next == grid {
            continue;
        }
        let intent = json!({"intent":"tone_restore","model":id,"column":col,
            "index":index,"expected_grid":crate::digest(&next)});
        send(&grid, col, Change::Scalar(index, value), &next, intent)?;
        grid = next;
        restored += 1;
    }
    for ((col, model), target) in masks {
        let (from, next) = compare::bypass(&grid, col, model)?;
        if from != target {
            let intent = json!({"intent":"tone_restore_bypass","model":model,"column":col,
                "target":target,"expected_grid":crate::digest(&next)});
            send(&grid, col, Change::Bypass(model, target), &next, intent)?;
            grid = next;
            restored += 1;
        }
    }
    ensure!(
        grid == loaded,
        "QC tone did not restore all settings outside the requested files"
    );
    let mut report =
        json!({"steps":steps,"restored_controls":restored,"restored_insertion":grid==inserted});
    if selector_writes > 0 {
        report["selector_writes"] = selector_writes.into();
        report["cleared_by_blank_selection"] = true.into();
    }
    Ok((grid, report))
}
