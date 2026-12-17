//! Distinguish a from-source construction from what sparse edits can
//! actually reproduce on a compatible, separately supplied working grid.
//! No source-derived model defaults, native tail parameters, MIDI records
//! or expression metadata may be substituted for the observed values.
use super::{
    Address, Compiler, Definition, Operation, SCENES, grid_requests, paths, receiver, sparse, start,
};
use crate::qc::preset::{self, Param, ParamValue, Preset};
use anyhow::{Context, Result, ensure};
use prost::Message;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(crate) struct Checkpoint {
    pub report: Value,
    pub before: Vec<u8>,
    pub projected: Option<Vec<u8>>,
}

pub(super) fn placements(target: &Definition, base: &Definition) -> Vec<Value> {
    let mut changes = vec![];
    for (r, (want, got)) in target.rows.iter().zip(&base.rows).enumerate() {
        if (want.input_port, want.output_port) != (got.input_port, got.output_port) {
            changes.push(json!({"row":r+1,"role":"ports","expected":[want.input_port,want.output_port],"observed":[got.input_port,got.output_port]}));
        }
        if want.split_points != got.split_points {
            changes.push(json!({"row":r+1,"role":"split_points","expected":want.split_points,"observed":got.split_points}));
        }
        for (i, (cell, other)) in want.cells.iter().zip(&got.cells).enumerate() {
            let expected = cell.as_ref().map(|c| c.model.id);
            let observed = other.as_ref().map(|c| c.model.id);
            if expected != observed {
                let reason = match (expected, observed) {
                    (Some(_), None) => "needs_insertion_and_default_readback",
                    (None, Some(_)) => "unexpected_occupied_cell",
                    _ => "different_model",
                };
                changes.push(json!({"cell":format!("R{}C{}",r+1,i+1),"expected":expected,"observed":observed,"reason":reason}));
            }
        }
        for (role, w, g) in [
            ("input", Some(&want.input), Some(&got.input)),
            ("output", Some(&want.output), Some(&got.output)),
            ("splitter", want.splitter.as_ref(), got.splitter.as_ref()),
            (
                "combined_splitter",
                want.combined_splitter.as_ref(),
                got.combined_splitter.as_ref(),
            ),
            ("mixer", want.mixer.as_ref(), got.mixer.as_ref()),
        ] {
            let expected = w.map(|m| m.id);
            let observed = g.map(|m| m.id);
            if expected != observed {
                changes
                    .push(json!({"row":r+1,"role":role,"expected":expected,"observed":observed}));
            }
        }
    }
    changes
}

fn param(p: &mut Preset, at: Address, model: u32, index: usize) -> Result<&mut Param> {
    receiver::block(p, at, model)?
        .params
        .get_mut(index)
        .context("missing observed QC parameter")
}

fn affected(scene: Option<char>) -> Result<std::ops::Range<usize>> {
    if let Some(s) = scene {
        let i = SCENES
            .iter()
            .position(|&v| v == s)
            .context("unknown scene")?;
        Ok(i..i + 1)
    } else {
        Ok(0..8)
    }
}

fn apply_value(p: &mut Param, scene: Option<char>, value: &ParamValue) -> Result<bool> {
    ensure!(
        p.scene_mode == scene.is_some() && p.param_values.len() == 8,
        "invalid QC assignment or incomplete parameter table"
    );
    let values = &mut p.param_values[affected(scene)?];
    if values
        .iter()
        .all(|v| v.encode_to_vec() == value.encode_to_vec())
    {
        return Ok(false);
    }
    values.fill(value.clone());
    Ok(true)
}

// Returns true only when this individual received setting changes. If the
// bypass assignment itself isn't supported, leave all of its values alone.
pub(super) fn apply(p: &mut Preset, op: &Operation) -> Result<bool> {
    match op {
        Operation::Parameter {
            at,
            model,
            index,
            scene_assigned,
            ..
        } if sparse::support(*at, *model, *index) => {
            let v = param(p, *at, *model, *index)?;
            let changed = v.scene_mode != *scene_assigned;
            v.scene_mode = *scene_assigned;
            Ok(changed)
        }
        Operation::Value {
            at,
            model,
            index,
            value,
            ..
        } if sparse::exact_shared(op) => {
            value.normalized()?;
            let observed = param(p, *at, *model, *index)?;
            let plain = super::plain_expression();
            ensure!(
                observed.expression == plain.expression
                    && observed.expression_min == plain.expression_min
                    && observed.expression_max == plain.expression_max,
                "expression-bound native QC value"
            );
            for v in &observed.param_values {
                v.normalized()?;
            }
            apply_value(observed, None, value)
        }
        Operation::Value {
            at,
            model,
            index,
            scene,
            value,
        } if sparse::support(*at, *model, *index) => {
            apply_value(param(p, *at, *model, *index)?, *scene, value)
        }
        Operation::AssignBypass {
            at,
            model,
            scene_assigned: true,
        } if crate::qc::models::bypass(*model).is_some() => {
            let b = receiver::block(p, *at, *model)?;
            ensure!(
                crate::qc::models::bypass(*model) == Some(b.params.len())
                    && b.bypass_expression.len() <= 1
                    && b.bypass_expression
                        .iter()
                        .all(super::super::states::unassigned)
                    && b.expression_bypass_info.is_empty(),
                "QC scene bypass address or expression binding changed"
            );
            let tail = b.params.last().context("missing QC parameter trailer")?;
            let plain = super::plain_expression();
            ensure!(
                !tail.scene_mode
                    && tail.expression == plain.expression
                    && tail.expression_min == plain.expression_min
                    && tail.expression_max == plain.expression_max
                    && tail.param_values.len() == 8
                    && tail
                        .param_values
                        .iter()
                        .all(|v| v.normalized().ok() == Some(0.)),
                "invalid QC parameter trailer before bypass assignment"
            );
            let mask = receiver::bypass(p, *at, *model)?;
            ensure!(
                mask.scene_mode.is_some() && mask.scenes.len() == 8,
                "missing QC bypass assignment"
            );
            Ok(mask.scene_mode.replace(true) != Some(true))
        }
        Operation::Bypass {
            at,
            model,
            scene,
            bypassed,
        } => {
            let b = receiver::bypass(p, *at, *model)?;
            ensure!(b.scenes.len() == 8, "incomplete QC bypass table");
            if b.scene_mode != Some(scene.is_some()) {
                return Ok(false);
            }
            let flags = &mut b.scenes[affected(*scene)?];
            if flags.iter().all(|v| v.bypass == *bypassed) {
                return Ok(false);
            }
            flags.fill(preset::Flag { bypass: *bypassed });
            Ok(true)
        }
        Operation::Label { label, scene } => {
            let target = &mut p.scene_labels[affected(Some(*scene))?.start];
            let changed = *target != *label;
            target.clone_from(label);
            Ok(changed)
        }
        Operation::Color { color, scene } => {
            let target = &mut p.scene_colors[affected(Some(*scene))?.start];
            let changed = *target != *color;
            *target = *color;
            Ok(changed)
        }
        Operation::Stomp { .. } | Operation::Momentary { .. } => super::stomp::project(p, op),
        // In particular, do not "correct" an on-load program or native
        // switch/level by copying every remaining field from the source.
        _ => Ok(false),
    }
}

pub(crate) fn checkpoint(requested: &Definition, observed: &[u8]) -> Result<Checkpoint> {
    let baseline = start::decode_working(observed)?;
    let before = baseline.encode()?;
    let mut target = Definition::read(&requested.encode()?)?;
    let issues = placements(&target, &baseline);
    let mut gaps = baseline.installation_layout_gaps();
    if crate::firmware::check_qc_tags(&json!(baseline.firmware)).is_err() {
        gaps.push("unsupported_observed_firmware".into());
    }
    let midi_match = json!(baseline.midi) == json!(target.midi);
    let mut report = json!({"target_name":target.name,"name_matches":target.name==baseline.name,
        "name_assigned_only_at_create":true,"model_layout_issues":gaps,"placement_issues":issues,
        "midi_matches":midi_match,"expected_midi":target.midi,"observed_midi":baseline.midi,
        "observed_sha256":crate::digest(observed),"working_grid_only":true,
        "includes_midi_writes":false,"includes_model_default_substitution":false,
        "device_write_allowed":false,"save_verified":false,"device_access":false,
        "hardware_ready":false,"simulated":true,"controls_replayed":false});
    if !issues.is_empty() || !gaps.is_empty() {
        return Ok(Checkpoint {
            before,
            projected: None,
            report,
        });
    }
    let mut steps = Compiler::compile(&target)?;
    grid_requests::exercise(&mut steps)?;
    sparse::exercise(&mut steps)?;
    let mut current = Preset::decode(before.as_slice())?;
    let mut changes = Vec::new();
    let mut counts = BTreeMap::new();
    for (i, op) in steps.iter().enumerate() {
        if matches!(op, Operation::Stomp { .. } | Operation::Momentary { .. })
            && !(super::stomp::supported(&target) && super::stomp::supported(&baseline))
        {
            continue;
        }
        if apply(&mut current, op)? {
            let entry = serde_json::to_value(op)?;
            let operation = entry["op"]
                .as_str()
                .context("missing QC operation name")?
                .to_string();
            *counts.entry(operation).or_insert(0usize) += 1;
            changes.push(json!({"step":i+1,"change":entry}));
        }
    }
    let projected = current.encode_to_vec();
    let decoded = Definition::read(&projected)?;
    let path = paths::audit(&decoded);
    // The only name change would be on a subsequent CREATE. Do not
    // simulate a working-grid rename to make an exact comparison pass.
    target.name = baseline.name;
    let match_without_name = target.encode()? == projected;
    report["controls_replayed"] = true.into();
    report["projected_path"] = path;
    report["settings_match_except_create_name"] = match_without_name.into();
    report["changed_operation_count"] = changes.len().into();
    report["changes_by_type"] = json!(counts);
    report["changes"] = json!(changes);
    report["projected_sha256"] = crate::digest(&projected).into();
    Ok(Checkpoint {
        before,
        projected: Some(projected),
        report,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::qc::source::States;
    use crate::qc::source::tests::{install_grid, neutral_grid};

    #[test]
    fn bad_observed_bypass_layout_or_expression_cannot_enable_assignment() -> Result<()> {
        let data = crate::qc::source::example_preset()?.encode()?;
        let op = Operation::AssignBypass {
            at: Address::Cell { row: 0, column: 1 },
            model: 46,
            scene_assigned: true,
        };
        for kind in ["missing", "expression", "trailer", "switch", "width", "ok"] {
            let mut p = Preset::decode(data.as_slice())?;
            p.bypass[0].columns[1].scene_mode = Some(false);
            p.bypass[0].columns[1].scenes = super::super::flags(&[false; 8]);
            let b = &mut p.chains[0].models[1];
            match kind {
                "missing" => p.bypass[0].columns[1].scene_mode = None,
                "expression" => {
                    let mut x = super::super::plain_expression();
                    x.expression = Some(1);
                    b.bypass_expression.push(x);
                }
                "trailer" => b.params[4].param_values[6] = ParamValue::from_float(0.1),
                "switch" => b.params[4].scene_mode = true,
                "width" => {
                    b.params.pop();
                }
                "ok" => {}
                _ => unreachable!(),
            }
            let before = p.encode_to_vec();
            if kind == "ok" {
                assert!(apply(&mut p, &op)?);
                assert_eq!(p.bypass[0].columns[1].scene_mode, Some(true));
                assert!(!apply(&mut p, &op)?);
            } else {
                assert!(apply(&mut p, &op).is_err(), "{kind}");
                assert_eq!(before, p.encode_to_vec());
            }
        }
        Ok(())
    }

    #[test]
    fn replay_changes_only_transported_fields_on_an_independent_layout() -> Result<()> {
        let raw = install_grid("Control");
        let target = Definition::read(&raw)?;
        let mut old = target.clone();
        old.scenes.get_mut(&'B').unwrap().label = "Earlier".into();
        old.scenes.get_mut(&'H').unwrap().color = 255;
        let cell = old.rows[0].cells[0].as_mut().unwrap();
        cell.bypass = States::Scenes(SCENES.into_iter().map(|c| (c, false)).collect());
        cell.model.parameters[1].values = States::Shared(json!(false));
        cell.model.parameters[2].values = States::Shared(json!(1.0));
        let before = old.encode()?;
        let changed = checkpoint(&target, &before)?;
        assert_eq!(changed.projected.as_deref(), Some(raw.as_slice()));
        assert_eq!(changed.report["changes_by_type"]["parameter"], 2);
        assert_eq!(changed.report["changes_by_type"]["bypass"], 4);
        assert_eq!(changed.report["settings_match_except_create_name"], true);
        let noop = checkpoint(&target, &raw)?;
        assert_eq!(noop.report["changed_operation_count"], 0);
        assert_eq!(noop.before, noop.projected.unwrap());
        Ok(())
    }

    #[test]
    fn missing_or_protected_settings_are_never_filled_from_the_expected_source() -> Result<()> {
        let target = Definition::read(&install_grid("Wanted"))?;
        let mut old = target.clone();
        old.name = "New".into();
        old.midi.on_load.clear();
        old.default_scene = 'G';
        old.rows[0].cells[0].as_mut().unwrap().bypass = States::Shared(true);
        old.tempo_program.parameters[1].values = States::Shared(json!({"float_value":0.5}));
        let previous = old.encode()?;
        let result = checkpoint(&target, &previous)?;
        assert_eq!(result.report["settings_match_except_create_name"], false);
        assert_eq!(result.report["midi_matches"], false);
        assert_eq!(result.projected, Some(previous));
        let empty = checkpoint(&target, &neutral_grid()?)?;
        assert!(empty.projected.is_none());
        assert_eq!(empty.report["controls_replayed"], false);
        let mut misdirected = target.clone();
        misdirected.rows[0].cells.swap(0, 3);
        assert!(
            checkpoint(&target, &misdirected.encode()?)?
                .projected
                .is_none()
        );
        Ok(())
    }
}
