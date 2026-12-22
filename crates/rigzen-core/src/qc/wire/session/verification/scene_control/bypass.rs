//! A bypass assignment uses the address just past the native trailer.
//! Its value is a grid flag, separate from the model's numeric parameters.
use super::*;
use crate::qc::{
    preset::{Flag, ParamValue},
    source::repository::Trial,
};

pub(super) fn review(trial: &Trial) -> Result<Value> {
    let model = trial.id;
    let mut grid = rehearse::blank();
    let blank = grid.encode_to_vec();
    Step::Insert { model }.packet(u64::MAX, &blank)?;
    let mut block = rehearse::synthetic(trial);
    let trailer = &mut block.params[trial.count];
    trailer.expression = Some(0);
    trailer.expression_min = Some(0.);
    trailer.expression_max = Some(1.);
    trailer.param_values.fill(ParamValue::from_float(0.));
    grid.chains[2].models[0] = block;
    let mask = &mut grid.bypass[2].columns[0];
    mask.scene_mode = Some(false);
    mask.scenes = vec![
        Flag {
            bypass: trial.bypass.unwrap_or(false)
        };
        8
    ];
    let insertion = grid.encode_to_vec();
    compare::inserted(&blank, &insertion, trial)?;
    cycle(trial, &insertion, |step, old, _| {
        step.packet(u64::MAX, old)?;
        Ok(())
    })?;
    Ok(json!({"model":model,"plugin":trial.plugin,
        "controls":[{"key":"bypass","assignment_index":trial.measured_bypass_index()?}]}))
}

pub(super) fn cycle(
    trial: &Trial,
    insertion: &[u8],
    mut check: impl FnMut(Step, &[u8], &[u8]) -> Result<()>,
) -> Result<Vec<u8>> {
    let model = trial.id;
    let index = trial.measured_bypass_index()?;
    compare::check_bypass_address(insertion, 2, 0, trial)?;
    let (from, assigned) = compare::assign_bypass(insertion, 2, 0, model)?;
    ensure!(
        trial.bypass.is_none_or(|expected| expected == from),
        "QC insertion bypass differs from the shared reversal for {model}"
    );
    let changed = compare::scene_bypass(&assigned, 2, 0, model, 0, !from)?;
    ensure!(
        changed != assigned && compare::scene_bypass(&changed, 2, 0, model, 0, from)? == assigned,
        "non-reversible QC scene bypass"
    );
    check(Step::AssignBypass { index }, insertion, &assigned)?;
    for (bypassed, old, next) in [(!from, &assigned, &changed), (from, &changed, &assigned)] {
        check(Step::BypassA { model, bypassed }, old, next)?;
    }
    Ok(assigned)
}
