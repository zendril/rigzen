//! Analyze a single change between archived vacant working grids. This
//! cannot identify the command that caused it or confer a live permission.
use super::*;
use crate::qc::{decode_binary, preset::Preset};
use prost::Message;

fn checked_grid(bound: &Binding, sample: &VacantGrid, affected: &[usize]) -> Result<Preset> {
    let grid = decode_binary(sample.working_grid())?;
    let report = sample.report(false)?;
    ensure!(
        sample.scene() == 'A'
            && sample.dirty()
            && grid.name.is_empty()
            && report["nonempty_midi_records"] == 0
            && report["stomp_mappings"] == 0
            && grid.legacy_stomp_mode_stomp_data.is_empty()
            && report["occupied_working_cells"] == bound.blocks.len()
            && grid.bypass.len() == 4
            && grid.bypass[0].columns.len() == 8,
        "expected a dirty, untitled QC grid on scene A without MIDI or footswitch assignments"
    );
    let row = &grid.chains[0];
    ensure!(
        (row.in_portid, row.out_portid) == (1, 19)
            && row.split_control_points.is_empty()
            && !bound.draft.doc.routed()
            && bound
                .blocks
                .iter()
                .all(|(&column, trial)| row.models[usize::from(column.column())].hash == trial.id),
        "observed working row differs from the QC chain"
    );
    for &column in affected {
        let block = &row.models[column];
        let mask = &grid.bypass[0].columns[column];
        ensure!(
            !block.sidechain_sink_flag.unwrap_or(false)
                && !block.sidechain_source_flag.unwrap_or(false)
                && block.expression_bypass_info.is_empty()
                && block
                    .bypass_expression
                    .iter()
                    .all(|e| matches!(e.expression, None | Some(0)))
                && block
                    .params
                    .iter()
                    .all(|p| !p.scene_mode && matches!(p.expression, None | Some(0)))
                && !mask.scene_mode.unwrap_or(false)
                && mask.scenes.windows(2).all(|pair| pair[0] == pair[1]),
            "structural observation includes an assigned or sidechain cell"
        );
        if block.hash == 0 {
            let (model, bypass) = compare::cell_bytes(sample.working_grid(), column)?;
            ensure!(
                block.params.is_empty()
                    && block.bypass_expression.is_empty()
                    && (mask.scenes.is_empty() || mask.scenes.len() == 8)
                    && mask.scenes.iter().all(|f| !f.bypass)
                    && block.encode_to_vec() == model
                    && mask.encode_to_vec() == bypass,
                "unexpected retained state in empty QC cell"
            );
        } else {
            let trial = &bound.blocks[&Slot::cell(0, u8::try_from(column)?)];
            ensure!(
                block.params.len() == trial.count + 1 && mask.scenes.len() == 8,
                "unexpected model or bypass layout in observed QC cell"
            );
        }
    }
    Ok(grid)
}

impl Draft {
    /// Compare structure only. Neither archive is a saved preset or a
    /// substitute for the original session's complete write journal.
    pub fn analyze_chain(
        &self,
        catalog: &Catalog,
        edit: &Value,
        before: &VacantGrid,
        after: &VacantGrid,
    ) -> Result<Value> {
        let (next, mut report) = self.chain_revision(catalog, edit)?;
        successor(before, after, before.position(), true)?;
        catalog.check_trial_device(before.device())?;
        ensure!(
            Catalog::from_target(before.target_data().1)?.draft_sha() == catalog.target_sha()?,
            "chain observations and authoring catalog differ"
        );
        let original = Binding::new(self, catalog, Purpose::Rehearsal)?;
        let revised = Binding::new(&next, catalog, Purpose::Rehearsal)?;
        let affected = (0_u8..8)
            .filter(|c| {
                original.blocks.get(&Slot::cell(0, *c)).map(|b| b.id)
                    != revised.blocks.get(&Slot::cell(0, *c)).map(|b| b.id)
            })
            .map(usize::from)
            .collect::<Vec<_>>();
        ensure!(
            (1..=2).contains(&affected.len()),
            "expected exactly one QC chain edit"
        );
        let old = checked_grid(&original, before, &affected)?;
        let new = checked_grid(&revised, after, &affected)?;
        let a = before.working_grid();
        let b = after.working_grid();
        compare::unchanged_outside_cells(a, b, 0, &affected)?;
        match affected.as_slice() {
            [first, second] => {
                ensure!(
                    compare::cell_bytes(a, *first)? == compare::cell_bytes(b, *second)?
                        && compare::cell_bytes(a, *second)? == compare::cell_bytes(b, *first)?,
                    "QC move did not preserve the model and bypass bytes"
                );
            }
            [c] if new.chains[0].models[*c].hash != 0 => {
                let col = Slot::cell(0, u8::try_from(*c)?);
                if old.chains[0].models[*c].hash == 0 {
                    compare::insertion(a, b, &revised.blocks[&col], 0, *c, (1, 19))?;
                }
                revised.inspect_columns(b, true, |k| k == col)?;
            }
            [_] => {}
            _ => anyhow::bail!("expected a single QC operation"),
        }
        report["observations"] = json!({
            "scope":"working_grid_structure","matches":true,"directory_unchanged":true,
            "neighbors_unchanged":true,"excludes_device_dsp_layout_codes":true,
            "requested_settings_verified":false,"native_command_identified":false,
            "device_write_allowed":false,"saved_preset_verified":false
        });
        Ok(report)
    }
}
