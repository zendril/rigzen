//! Bypass writes are independent deliveries. Never turn off the last
//! active block in a branch while waiting for a later enable.
use super::*;

fn branch_edit(bound: &Binding, step: &Step) -> Option<(Slot, Option<char>, bool)> {
    let Step::Edit((slot, Key::Bypass(scene)), Raw::Bypass(value)) = step else {
        return None;
    };
    let span = bound.draft.doc.split_at(slot.row() & !1)?;
    (span.split..=span.merge)
        .contains(&(slot.column() + 1))
        .then_some((*slot, *scene, *value))
}

// An initial placement may still need to enable a newly inserted block
// in another scene. Check precisely the row and scenes this step disables.
pub(super) fn safe_after(bound: &Binding, step: &Step, bytes: &[u8]) -> Result<bool> {
    let Some((slot, scene, true)) = branch_edit(bound, step) else {
        return Ok(true);
    };
    Ok(!bound
        .inactive_branches(bytes, false, None)?
        .into_iter()
        .any(|(row, s)| slot.row() == row && scene.is_none_or(|target| target == s)))
}

fn simulate(bound: &Binding, current: &[u8], steps: &[Step]) -> Result<(Vec<u8>, bool)> {
    let mut grid = current.to_vec();
    let mut safe = true;
    for (i, step) in steps.iter().enumerate() {
        step.request(bound, u64::MAX, i)?;
        grid = step.project(bound, &grid)?;
        safe &= safe_after(bound, step, &grid)?;
    }
    Ok((grid, safe))
}

pub(super) fn project(
    bound: &Binding,
    current: &[u8],
    steps: &mut Vec<Step>,
    can_apply: bool,
) -> Result<(Vec<u8>, Option<Value>)> {
    // Preserve already-safe request order and approval hashes, including
    // the order of verified historical session readbacks.
    let (expected, safe) = simulate(bound, current, steps)?;
    if safe || !can_apply {
        return Ok((expected, None));
    }

    // All shared enables run on A before visits to B through H. Finish
    // each scene's enables before disabling its old blocks. A shared
    // disable affects all eight scenes, so wait for the final return to A.
    let mut scene_end = Vec::new();
    let mut shared = Vec::new();
    for step in std::mem::take(steps) {
        match branch_edit(bound, &step) {
            Some((_, None, true)) => shared.push(step),
            Some((_, Some(_), true)) => scene_end.push(step),
            _ => {
                if matches!(step, Step::Select { .. }) {
                    steps.append(&mut scene_end);
                }
                steps.push(step);
            }
        }
    }
    steps.append(&mut scene_end);
    steps.append(&mut shared);
    let (projected, safe) = simulate(bound, current, steps)?;
    ensure!(
        safe && projected == expected,
        "QC bypass revision cannot keep an active block on every branch"
    );
    let order = steps
        .iter()
        .filter_map(|step| {
            let (slot, scene, bypass) = branch_edit(bound, step)?;
            Some(json!({"at":binding::at(slot),"scene":scene,"bypass":bypass}))
        })
        .collect();
    Ok((projected, Some(Value::Array(order))))
}
