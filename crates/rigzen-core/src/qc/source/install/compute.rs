//! Recompute changes from the reviewed source and a verified observation.
//! There is no API for importing steps or supplying unverified defaults.
use super::{action::Action, *};
use crate::qc::preset::Preset;

fn ports(row: &super::super::Row) -> (u32, u32) {
    (row.input_port, row.output_port)
}

pub(super) fn check_target(d: &Definition) -> Result<()> {
    ensure!(
        d.installation_layout_gaps().is_empty(),
        "QC target model layout is unverified"
    );
    let path = paths::audit(d);
    ensure!(
        path["status"] == "traced",
        "unsupported QC routing: {}",
        path["issues"]
    );
    ensure!(
        d.default_scene == 'A',
        "only QC default scene A is supported"
    );
    ensure!(
        d.stomps.labels.is_empty()
            && d.stomps.single_labels.is_empty()
            && d.stomps.assignments.is_empty()
            && d.stomps.momentary.is_empty(),
        "QC stomp creation is unsupported"
    );
    ensure!(
        d.midi.general.is_empty() && d.midi.general_v2.is_empty(),
        "general QC MIDI assignments are unsupported"
    );
    ensure!(
        d.scenes
            .values()
            .all(|x| x.label.len() <= 32 && !x.label.chars().any(char::is_control)),
        "unsupported QC scene label"
    );
    for cell in d.rows.iter().flat_map(|r| &r.cells).flatten() {
        ensure!(
            matches!(cell.bypass, States::Shared(_)) || cell.model.id == 46,
            "unverified scene bypass assignment"
        );
    }
    Ok(())
}

/// A phase boundary is deliberate. Every insertion must return a complete
/// independent parameter table before another block can be requested.
pub(super) fn topology(
    target: &Definition,
    base: &Definition,
) -> Result<(Vec<Action>, Vec<Action>)> {
    let mut routes = vec![];
    let mut models = vec![];
    let mut order = vec![];
    // Connect the downstream lane before directing signal into it.
    for row in [2u8, 0, 1, 3] {
        let from = &base.rows[row as usize];
        let to = &target.rows[row as usize];
        if ports(from) != ports(to) {
            ensure!(row == 0 || row == 2, "unrecognized QC port change");
            let (input, output) = ports(to);
            routes.push(Action::Ports { row, input, output });
        }
    }
    for (i, (from, to)) in base.rows.iter().zip(&target.rows).enumerate() {
        if from.split_points != to.split_points {
            let [points] = to.split_points.as_slice() else {
                anyhow::bail!("unrecognized QC split change")
            };
            ensure!(
                i == 2
                    && matches!(from.split_points.as_slice(),[point] if point.split == -1 && point.mix == -1)
                    && (1..8).contains(&points.split)
                    && (points.split + 1..8).contains(&points.mix),
                "unverified QC split change"
            );
            routes.push(Action::Split {
                row: i as u8,
                points: points.clone(),
            });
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
            let row = i as u8;
            let column = c as u8;
            // Finish both branches before placing the shared output.
            let rank = if row == 2 && to.split_points.first().is_some_and(|p| p.mix < c as i32) {
                4
            } else {
                row
            };
            order.push((rank, column, row, cell.model.id));
        }
    }
    order.sort_unstable();
    for (_, column, row, model) in order {
        models.push(Action::Insert { row, column, model });
    }
    Ok((routes, models))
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
    if !complete {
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
