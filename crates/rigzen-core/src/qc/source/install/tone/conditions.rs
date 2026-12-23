//! A visible time or rate can depend on a separate shared mode switch.
//! Resolve that dependency into the reviewed definition and send the
//! switch on the correct side of any dependent value change.
use super::*;

pub(super) fn requirement(control: &models::Control) -> Option<(usize, bool)> {
    let c = control.condition.as_ref()?;
    // Registry validation guarantees a simple, unassigned switch domain.
    (control.build && control.range().is_some() && c.step.is_none())
        .then_some((c.control, c.key == "toggleOn"))
}

pub(super) fn bind(at: &str, block: &mut Block) -> Result<()> {
    for (i, c) in models::fields(block.id)
        .context("unknown QC model")?
        .iter()
        .enumerate()
    {
        let Some((index, expected)) = requirement(c) else {
            continue;
        };
        let field = setting_key(block.id, i);
        if !block.controls.contains_key(&field) {
            continue;
        }
        let key = setting_key(block.id, index);
        let mode = block.controls.entry(key.clone()).or_insert(json!(expected));
        ensure!(
            mode.as_bool() == Some(expected),
            "{at}.{field} requires shared {key} = {expected}"
        );
    }
    Ok(())
}

fn shared(model: &Model, index: usize) -> Result<bool> {
    let p = model
        .parameters
        .get(index)
        .context("missing mode control")?;
    ensure!(
        p.expression.is_none(),
        "the mode switch has an expression assignment"
    );
    let States::Shared(value) = &p.values else {
        anyhow::bail!("mode switch must be shared")
    };
    value.as_bool().context("invalid switch state")
}

// A knob can be unchanged while the mode changed on the device. A new
// time request must never be interpreted as permission to undo that edit.
pub(super) fn conflicts(
    next: &Tone,
    prior: &Tone,
    goal: &Definition,
    out: &mut Vec<super::reconcile::Conflict>,
) -> Result<()> {
    for (at, b) in &next.0.blocks {
        let old = &prior.0.blocks[at].controls;
        for (i, c) in models::fields(b.id)
            .context("unknown QC model")?
            .iter()
            .enumerate()
        {
            let Some((gate, expected)) = requirement(c) else {
                continue;
            };
            let key = setting_key(b.id, i);
            let Some(value) = b.controls.get(&key) else {
                continue;
            };
            // A re-entered display number may have a shorter spelling or
            // fewer digits than the original intent. Only a different
            // native setting (or a newly explicit request) needs the gate.
            if let Some(prior_value) = old.get(&key)
                && parameter_in(b.id, i, prior_value)?.normalized()?.to_bits()
                    == parameter_in(b.id, i, value)?.normalized()?.to_bits()
            {
                continue;
            }
            let (r, col) = grid_address(at)?;
            let model = &goal.rows[r].cells[col]
                .as_ref()
                .context("missing QC cell")?
                .model;
            let actual = shared(model, gate)?;
            if actual != expected {
                out.push(super::reconcile::Conflict::Mode {
                    control: format!("{at}.{}", setting_key(b.id, gate)),
                    reason: "required_mode_changed",
                    working: actual,
                    requested: expected,
                    required_by: key,
                });
            }
        }
    }
    Ok(())
}

fn position(actions: &[Action], owner: Address, index: usize) -> Option<usize> {
    actions.iter().position(|a| {
        matches!(a,Action::Setting{
        change:Operation::Value{at,index:n,scene:None,..}
    } if *at==owner && *n==index)
    })
}

pub(super) fn order(actions: &mut [Action], base: &Definition, goal: &Definition) -> Result<()> {
    for (r, row) in goal.rows.iter().enumerate() {
        for (col, slot) in row.cells.iter().enumerate() {
            let Some(cell) = slot else { continue };
            let model = &cell.model;
            let at = Address::Cell {
                row: r as u8,
                column: col as u8,
            };
            for (i, c) in models::fields(model.id)
                .context("unknown QC model")?
                .iter()
                .enumerate()
            {
                let Some((gate, expected)) = requirement(c) else {
                    continue;
                };
                let Some(knob) = position(actions, at, i) else {
                    continue;
                };
                let original = &base.rows[r].cells[col]
                    .as_ref()
                    .context("missing QC block")?
                    .model;
                let was_active = shared(original, gate)? == expected;
                let active = shared(model, gate)? == expected;
                ensure!(
                    was_active || active,
                    "cannot edit inactive {} at {}",
                    setting_key(model.id, i),
                    capabilities::owner(at)
                );
                if was_active != active {
                    let switch =
                        position(actions, at, gate).context("missing required QC switch change")?;
                    // Activate before setting, or reset the old override
                    // while still active before returning to synced mode.
                    if (active && switch > knob) || (was_active && knob > switch) {
                        actions.swap(switch, knob);
                    }
                }
            }
        }
    }
    Ok(())
}
