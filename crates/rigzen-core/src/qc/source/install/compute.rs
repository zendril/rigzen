//! Recompute changes from the reviewed source and a verified observation.
//! There is no API for importing steps or supplying unverified defaults.
use super::{action::Action, *};
use crate::qc::preset::Preset;

fn ports(row: &super::super::Row) -> (u32, u32) {
    (row.input_port, row.output_port)
}

// One source of truth for the live guard and the complete offline review.
// Keep independent faults so fixing the first does not hide the others.
pub(super) fn target_issues(d: &Definition, path: &Value) -> Vec<String> {
    let mut issues = d.installation_layout_gaps();
    if path["status"] != "traced" {
        issues.push("unsupported_routing".into());
    }
    // A split at column zero can be traced, but the insertion operation
    // only supports an interior split. Catch this before selecting a slot.
    if d.rows[2].split_points.iter().any(|p| p.split == 0) {
        issues.push("unverified_zero_column_split".into());
    }
    if d.default_scene != 'A' {
        issues.push("default_scene_not_a".into());
    }
    if !stomp::supported(d) {
        issues.push("stomp_creation_unsupported".into());
    }
    if !(d.midi.general.is_empty() && d.midi.general_v2.is_empty()) {
        issues.push("general_midi_unsupported".into());
    }
    for (letter, scene) in &d.scenes {
        if scene.label.len() > 32 || scene.label.chars().any(char::is_control) {
            issues.push(format!("{letter}.unsupported_scene_label"));
        }
    }
    for (i, row) in d.rows.iter().enumerate() {
        for (j, cell) in row.cells.iter().enumerate() {
            if let Some(c) = cell
                && !matches!(c.bypass, States::Shared(_))
                && (crate::qc::models::bypass(c.model.id) != Some(c.model.parameters.len())
                    || c.model.bypass_expression.len() > 1
                    || !c.model.expression_bypass_info.is_empty()
                    || !c
                        .model
                        .bypass_expression
                        .iter()
                        .all(super::super::states::unassigned))
            {
                issues.push(format!("R{}C{}.unverified_scene_bypass", i + 1, j + 1));
            }
        }
    }
    issues
}

pub(super) fn check_target(d: &Definition) -> Result<()> {
    let path = paths::audit(d);
    let issues = target_issues(d, &path);
    ensure!(
        issues.is_empty(),
        "unsupported QC build: {} (routing: {})",
        issues.join(", "),
        path["issues"]
    );
    Ok(())
}

/// Connect the downstream lane before directing signal into it.
pub(super) fn connect_ports(
    before: [(u32, u32); 4],
    target: [(u32, u32); 4],
) -> Result<Vec<Action>> {
    let mut routes = vec![];
    for row in [2u8, 0, 1, 3] {
        if before[row as usize] != target[row as usize] {
            ensure!(row == 0 || row == 2, "unrecognized QC port change");
            let (input, output) = target[row as usize];
            routes.push(Action::Ports { row, input, output });
        }
    }
    Ok(routes)
}

pub(super) fn connect_split(before: &[Split], points: &Split) -> Result<Action> {
    ensure!(
        matches!(before, [point] if point.split == -1 && point.mix == -1)
            && (1..8).contains(&points.split)
            && (points.split + 1..8).contains(&points.mix),
        "unverified QC split change"
    );
    Ok(Action::Split {
        row: 2,
        points: points.clone(),
    })
}

/// A phase boundary is deliberate. Every insertion must return a complete
/// independent parameter table before another block can be requested.
pub(super) fn topology(
    target: &Definition,
    base: &Definition,
) -> Result<(Vec<Action>, Vec<Action>)> {
    let mut routes = connect_ports(
        base.rows.each_ref().map(ports),
        target.rows.each_ref().map(ports),
    )?;
    let mut order = vec![];
    for (i, (from, to)) in base.rows.iter().zip(&target.rows).enumerate() {
        if from.split_points != to.split_points {
            let [points] = to.split_points.as_slice() else {
                anyhow::bail!("unrecognized QC split change")
            };
            ensure!(i == 2, "unverified QC split change");
            routes.push(connect_split(&from.split_points, points)?);
        }
        for (c, (current, goal)) in from.cells.iter().zip(&to.cells).enumerate() {
            let Some(cell) = goal else {
                ensure!(current.is_none(), "unexpected occupied QC cell");
                continue;
            };
            if let Some(existing) = current {
                ensure!(
                    existing.model.id == cell.model.id,
                    "different QC model at requested cell"
                );
                continue;
            }
            order.push((i as u8, c as u8, cell.model.id));
        }
    }
    Ok((routes, insertions(target, order)))
}

/// Use the same order with observed native targets and newly authored IDs.
/// Finish both branches before placing the shared output.
pub(super) fn insertions(target: &Definition, cells: Vec<(u8, u8, u32)>) -> Vec<Action> {
    ordered_insertions([None, target.rows[2].split_points.first()], cells)
}

pub(super) fn ordered_insertions(
    points: [Option<&Split>; 2],
    mut cells: Vec<(u8, u8, u32)>,
) -> Vec<Action> {
    cells.sort_unstable_by_key(|&(row, column, _)| {
        let pair = row / 2;
        let after = row.is_multiple_of(2)
            && points[usize::from(pair)].is_some_and(|p| p.mix < i32::from(column));
        (pair, if after { 2 } else { row % 2 }, column)
    });
    cells
        .into_iter()
        .map(|(row, column, model)| Action::Insert { row, column, model })
        .collect()
}

/// Rehearse the actual sparse subset over *observed* defaults. At an
/// intermediate layout, unplaced cells are simply absent. This also
/// verifies protected controls, expressions and untouched lane settings.
pub(super) fn settings(
    target: &Definition,
    base: &Definition,
    complete: bool,
) -> Result<Vec<Action>> {
    let mut goal = target.clone();
    goal.name.clone_from(&base.name);
    goal.midi.clone_from(&base.midi);
    ensure!(
        stomp::supported(target) && stomp::supported(base),
        "unsupported QC stomp group"
    );
    ensure!(
        target
            .stomps
            .assignments
            .starts_with(&base.stomps.assignments)
            && base
                .stomps
                .momentary
                .iter()
                .all(|(k, v)| target.stomps.momentary.get(k) == Some(v)),
        "QC stomp state differs from reviewed assignments"
    );
    if !complete {
        // All referenced blocks must exist before any assignment is planned.
        ensure!(
            base.stomps.assignments.is_empty(),
            "unexpected QC stomp during placement"
        );
        goal.stomps.clone_from(&base.stomps);
        goal.layout_codes = base.layout_codes;
        for (from, to) in base.rows.iter().zip(&mut goal.rows) {
            to.input_port = from.input_port;
            to.output_port = from.output_port;
            to.split_points.clone_from(&from.split_points);
            for (from, to) in from.cells.iter().zip(&mut to.cells) {
                if from.is_none() {
                    *to = None
                }
            }
        }
    }
    let expected = goal.encode()?;
    let mut p = Preset::decode(base.encode()?.as_slice())?;
    let mut changes = vec![];
    let mut ops = Compiler::compile(&goal)?;
    grid_requests::exercise(&mut ops)?;
    sparse::exercise(&mut ops)?;
    for op in ops {
        if matches!(op, Operation::SelectScene { .. }) {
            if complete {
                changes.push(Action::Setting { change: op });
            }
        } else if checkpoint::apply(&mut p, &op)? {
            // Check even intermediate defaults. Never continue inserting
            // models when an already observed setting has no live encoder.
            if matches!(
                op,
                Operation::Parameter { .. }
                    | Operation::Value { .. }
                    | Operation::AssignBypass { .. }
            ) {
                sparse::one(u64::MAX, &op)?;
            }
            changes.push(Action::Setting { change: op });
        }
    }
    ensure!(
        p.encode_to_vec() == expected,
        "protected QC settings or layout differ from the source after all supported edits"
    );
    // No-op stages cannot justify a hardware session. Scene A is already
    // active. If scene data changes, visit all eight and finish on A.
    let per_scene = changes.iter().any(|a| {
        matches!(
            a,
            Action::Setting {
                change: Operation::Value { scene: Some(_), .. }
                    | Operation::Bypass { scene: Some(_), .. }
            }
        )
    });
    changes.retain(|a| {
        !matches!(
            a,
            Action::Setting {
                change: Operation::SelectScene { .. }
            }
        ) || per_scene
    });
    if per_scene
        && let Some(index) = changes.iter().position(|a| {
            matches!(
                a,
                Action::Setting {
                    change: Operation::SelectScene { scene: 'A' }
                }
            )
        })
    {
        changes.remove(index);
    }
    Ok(changes)
}
