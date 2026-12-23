//! State machine for an empty working grid. It consumes only instructions,
//! tracks assignment and scene order, and produces a native projection.
use super::*;
use preset::{Block, Bypass, BypassRow, Chain, Flag, Param, Preset};

fn slot(p: &mut Preset, at: Address) -> Result<&mut Vec<Block>> {
    let row = match at {
        Address::Input { row }
        | Address::Output { row }
        | Address::Splitter { row }
        | Address::Combined { row }
        | Address::Mixer { row }
        | Address::Cell { row, .. } => row,
        Address::Tempo => return Ok(&mut p.tempo_program_data),
    };
    let r = p.chains.get_mut(row as usize).context("unknown QC row")?;
    Ok(match at {
        Address::Cell { .. } => &mut r.models,
        Address::Input { .. } => &mut r.input_control,
        Address::Output { .. } => &mut r.output_control,
        Address::Splitter { .. } => &mut r.splitter,
        Address::Combined { .. } => &mut r.combined_splitter,
        Address::Mixer { .. } => &mut r.mixer,
        Address::Tempo => unreachable!(),
    })
}

pub(super) fn block(p: &mut Preset, at: Address, model: u32) -> Result<&mut Block> {
    let index = match at {
        Address::Cell { column, .. } => column as usize,
        _ => 0,
    };
    let block = slot(p, at)?.get_mut(index).context("missing QC block")?;
    ensure!(
        block.hash == model && model != 0,
        "QC model changed at operation address"
    );
    Ok(block)
}

pub(super) fn bypass(p: &mut Preset, at: Address, model: u32) -> Result<&mut Bypass> {
    block(p, at, model)?;
    let Address::Cell { row, column } = at else {
        anyhow::bail!("bypass requires a grid cell")
    };
    p.bypass
        .get_mut(row as usize)
        .and_then(|r| r.columns.get_mut(column as usize))
        .context("missing QC bypass")
}

fn append<T: Clone>(dst: &mut Vec<T>, assigned: bool, scene: Option<char>, value: T) -> Result<()> {
    ensure!(
        scene.is_some() == assigned,
        "QC assignment changed before value"
    );
    if let Some(s) = scene {
        ensure!(
            SCENES.get(dst.len()) == Some(&s),
            "missing or duplicate scene value"
        );
        dst.push(value);
    } else {
        ensure!(dst.is_empty(), "duplicate shared QC value");
        dst.resize(8, value);
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Grid {
    preset: Preset,
    started: bool,
    active: Option<char>,
    pending: Option<char>,
    confirmed: usize,
    inspected: bool,
}

impl Grid {
    pub(super) fn execute(steps: Vec<Operation>) -> Result<Vec<u8>> {
        let mut grid = Self::default();
        grid.receive(0, steps)?;
        grid.finish()
    }

    pub(super) fn receive(
        &mut self,
        offset: usize,
        steps: impl IntoIterator<Item = Operation>,
    ) -> Result<()> {
        for (i, step) in steps.into_iter().enumerate() {
            self.apply(step, super::request_id(offset + i))
                .with_context(|| format!("QC instruction {}", offset + i + 1))?;
        }
        Ok(())
    }

    fn finish(self) -> Result<Vec<u8>> {
        ensure!(self.inspected, "QC working grid was not inspected");
        Ok(self.preset.encode_to_vec())
    }

    // Compare the partial receiver against a fresh replay before attempting
    // the suffix. A repeated insert or an omitted value must never be hidden.
    pub(super) fn continue_from(
        mut self,
        prefix: &[Operation],
        remaining: &[Operation],
    ) -> Result<Vec<u8>> {
        let mut expected = Self::default();
        expected.receive(0, prefix.iter().cloned())?;
        ensure!(
            !self.inspected
                && self.started == expected.started
                && self.active == expected.active
                && self.pending == expected.pending
                && self.confirmed == expected.confirmed
                && self.preset.encode_to_vec() == expected.preset.encode_to_vec(),
            "interrupted QC grid differs from the planned prefix"
        );
        self.receive(prefix.len(), remaining.iter().cloned())?;
        self.finish()
    }

    fn complete(&self) -> Result<()> {
        let p = &self.preset;
        ensure!(
            self.confirmed == 9 && self.active == Some('A') && self.pending.is_none(),
            "QC did not return to scene A"
        );
        ensure!(
            p.chains.len() == 4
                && p.bypass.len() == 4
                && p.scene_labels.len() == 8
                && p.scene_colors.len() == 8
                && p.default_scene.is_some(),
            "incomplete QC grid"
        );
        for (chain, row) in p.chains.iter().zip(&p.bypass) {
            ensure!(
                chain.input_control.len() == 1 && chain.output_control.len() == 1,
                "incomplete QC lane"
            );
            for (cell, flags) in chain.models.iter().zip(&row.columns) {
                ensure!(
                    flags.scenes.len() == 8 && flags.scene_mode.is_some() == (cell.hash != 0),
                    "incomplete grid bypass"
                );
            }
        }
        // A fresh decode also checks parameter tables, routing and stomp references.
        Definition::read(&p.encode_to_vec())?;
        Ok(())
    }

    fn apply(&mut self, op: Operation, id: u64) -> Result<()> {
        use Operation::*;
        ensure!(!self.inspected, "QC operation after terminal readback");
        ensure!(
            self.started != matches!(&op, Begin { .. }),
            "missing or repeated QC initialization"
        );
        if self.pending.is_some() {
            ensure!(
                matches!(op, ConfirmScene { .. }),
                "QC scene needs confirmation"
            );
        }
        if self.confirmed > 0 {
            ensure!(
                matches!(
                    op,
                    SelectScene { .. }
                        | ConfirmScene { .. }
                        | Value { .. }
                        | Bypass { .. }
                        | InspectUnsaved
                ),
                "QC setup after scene selection"
            );
        }
        let p = &mut self.preset;
        match op {
            Begin {
                name,
                volume,
                pan,
                tempo,
                scene_tempo,
                firmware,
                layout_codes,
                recompile_codes,
                migration_flag,
                side_chain_follow_exists,
            } => {
                ensure!(
                    !name.trim().is_empty()
                        && name == name.trim()
                        && !name.chars().any(char::is_control)
                        && volume.is_finite()
                        && pan.is_finite(),
                    "invalid QC name or level"
                );
                *p = Preset {
                    name,
                    volume: Some(volume),
                    pan: Some(pan),
                    tempo,
                    scene_tempo,
                    created_version: vec![firmware.created],
                    modified_version: vec![firmware.modified],
                    oldest_compatible_version: vec![firmware.oldest_compatible],
                    layout_code_1: vec![layout_codes[0]],
                    layout_code_2: vec![layout_codes[1]],
                    recompile_code_1: vec![recompile_codes[0]],
                    recompile_code_2: vec![recompile_codes[1]],
                    migration_flag: Some(migration_flag),
                    side_chain_follow_exists: Some(side_chain_follow_exists),
                    midi_messages: vec![MidiMessage::default(); 12],
                    midi_messages_general: vec![MidiMessage::default(); 10],
                    midi_messages_general_v2: vec![MidiMessage::default(); 120],
                    ..Default::default()
                };
                self.started = true;
            }
            Route {
                row,
                input_port,
                output_port,
                points,
                split_bypass,
                mix_bypass,
            } => {
                ensure!(
                    usize::from(row) == p.chains.len() && row < 4,
                    "QC routing row out of order"
                );
                p.chains.push(Chain {
                    in_portid: input_port,
                    out_portid: output_port,
                    split_control_points: points,
                    split_bypass: flags(&split_bypass),
                    mix_bypass: flags(&mix_bypass),
                    models: (0..8)
                        .map(|_| Block {
                            notify_flag: Some(false),
                            sidechain_sink_flag: Some(false),
                            sidechain_source_flag: Some(false),
                            ..Default::default()
                        })
                        .collect(),
                    ..Default::default()
                });
                p.bypass.push(BypassRow {
                    columns: (0..8)
                        .map(|_| preset::Bypass {
                            scenes: flags(&[false; 8]),
                            scene_mode: None,
                        })
                        .collect(),
                });
            }
            Insert {
                at,
                model,
                bypass_expression,
                expression_bypass_info,
                notify,
                sidechain_sink,
                sidechain_source,
            } => {
                ensure!(
                    p.chains.len() == 4 && model != 0,
                    "route all QC rows before placing a model"
                );
                let target = slot(p, at)?;
                let next = Block {
                    hash: model,
                    bypass_expression,
                    expression_bypass_info,
                    notify_flag: notify,
                    sidechain_sink_flag: sidechain_sink,
                    sidechain_source_flag: sidechain_source,
                    params: Vec::new(),
                };
                if let Address::Cell { column, .. } = at {
                    let dest = target
                        .get_mut(column as usize)
                        .context("unknown QC column")?;
                    ensure!(dest.hash == 0, "occupied QC cell");
                    *dest = next;
                } else {
                    ensure!(target.is_empty(), "repeated lane or tempo model");
                    target.push(next);
                }
            }
            Parameter {
                at,
                model,
                index,
                scene_assigned,
                expression,
            } => {
                let b = block(p, at, model)?;
                ensure!(
                    index == b.params.len() && index < 128,
                    "QC parameter order changed"
                );
                b.params.push(Param {
                    expression: expression.expression,
                    expression_min: expression.expression_min,
                    expression_max: expression.expression_max,
                    scene_mode: scene_assigned,
                    ..Default::default()
                });
            }
            Value {
                at,
                model,
                index,
                scene,
                value,
            } => {
                ensure!(
                    scene == self.active && self.confirmed <= 8,
                    "QC parameter targets wrong scene"
                );
                let b = block(p, at, model)?;
                let param = b.params.get_mut(index).context("undeclared QC parameter")?;
                let value = if let Address::Cell { row, column } = at
                    && crate::qc::edit::supported(model, index, scene.is_some())
                {
                    let decoded = crate::qc::wire::rehearse_scalar(
                        id,
                        row,
                        column,
                        index,
                        value.normalized()?,
                    )?;
                    ParamValue::from_float(decoded)
                } else {
                    value
                };
                append(&mut param.param_values, param.scene_mode, scene, value)?;
            }
            AssignBypass {
                at,
                model,
                scene_assigned,
            } => {
                let mask = bypass(p, at, model)?;
                ensure!(
                    mask.scene_mode.replace(scene_assigned).is_none(),
                    "duplicate QC bypass assignment"
                );
                mask.scenes.clear();
            }
            Bypass {
                at,
                model,
                scene,
                bypassed,
            } => {
                ensure!(
                    scene == self.active && self.confirmed <= 8,
                    "QC bypass targets wrong scene"
                );
                let mask = bypass(p, at, model)?;
                append(
                    &mut mask.scenes,
                    mask.scene_mode.context("missing bypass assignment")?,
                    scene,
                    Flag { bypass: bypassed },
                )?;
            }
            Stomp { mapping } => {
                ensure!(
                    p.chains
                        .get(mapping.row as usize)
                        .and_then(|r| r.models.get(mapping.column as usize))
                        .is_some_and(|m| m.hash != 0),
                    "stomp targets an empty cell"
                );
                p.stomp_mode_assignments.push(mapping);
            }
            StompLabel {
                single,
                index,
                label,
            } => {
                let dst = if single {
                    &mut p.single_stomp_labels
                } else {
                    &mut p.stomp_labels
                };
                ensure!(
                    dst.insert(index, label).is_none(),
                    "duplicate QC stomp label"
                );
            }
            Momentary { index, enabled } => ensure!(
                p.stomp_is_momentary.insert(index, enabled).is_none(),
                "duplicate QC momentary state"
            ),
            Midi {
                table,
                index,
                message,
            } => {
                let entries = match table {
                    Table::OnLoad => &mut p.midi_messages,
                    Table::General => &mut p.midi_messages_general,
                    Table::GeneralV2 => &mut p.midi_messages_general_v2,
                };
                let cell = entries
                    .get_mut(index)
                    .context("QC MIDI position out of bounds")?;
                ensure!(
                    *cell == MidiMessage::default() && message != MidiMessage::default(),
                    "duplicate or absent QC MIDI message"
                );
                *cell = message;
            }
            Label { scene, label } => {
                ensure!(
                    SCENES.get(p.scene_labels.len()) == Some(&scene),
                    "QC scene labels out of order"
                );
                p.scene_labels.push(label);
            }
            Color { scene, color } => {
                ensure!(
                    SCENES.get(p.scene_colors.len()) == Some(&scene),
                    "QC scene colors out of order"
                );
                p.scene_colors.push(color);
            }
            DefaultScene { scene } => {
                ensure!(p.default_scene.is_none(), "repeated QC default scene");
                p.default_scene = Some(
                    SCENES
                        .iter()
                        .position(|c| *c == scene)
                        .context("invalid QC default scene")? as u32,
                );
            }
            SelectScene { scene } => {
                ensure!(
                    "ABCDEFGHA"
                        .as_bytes()
                        .get(self.confirmed)
                        .map(|&c| char::from(c))
                        == Some(scene),
                    "unexpected QC scene selection"
                );
                self.pending = Some(scene);
            }
            ConfirmScene { scene } => {
                ensure!(
                    self.pending.take() == Some(scene),
                    "QC scene confirmation mismatch"
                );
                self.active = Some(scene);
                self.confirmed += 1;
            }
            InspectUnsaved => {
                self.complete()?;
                self.inspected = true;
            }
        }
        Ok(())
    }
}

#[test]
fn changed_partial_grid_cannot_continue_even_when_the_cursor_matches() -> Result<()> {
    let d = Definition::read(&super::super::tests::grid())?;
    let steps = instructions(&d)?.inbound;
    let at = steps
        .iter()
        .position(|op| {
            matches!(
                op,
                Operation::Insert {
                    at: Address::Cell { .. },
                    ..
                }
            )
        })
        .unwrap();
    let (prefix, rest) = steps.split_at(at + 1);
    let mut observed = Grid::default();
    observed.receive(0, prefix.iter().cloned())?;
    observed.preset.name.push('X');
    let err = observed.continue_from(prefix, rest).unwrap_err();
    assert!(err.to_string().contains("differs from the planned prefix"));
    Ok(())
}
