//! This exercise shares the authorized planner's control resolution,
//! native comparison and request encoders. It creates no VacantGrid,
//! Session, Permit, journal or evidence, and cannot reach a device.
use super::*;
use crate::qc::{
    preset::{Flag, ParamValue, Preset},
    wire::catalog_rehearse,
};
use prost::Message;

fn apply(binding: &Binding, delta: &Delta, grid: &[u8]) -> Result<Vec<u8>> {
    ensure!(delta.review["can_apply"] == true, "synthetic QC conflict");
    let mut current = grid.to_vec();
    for (i, step) in delta.steps.iter().enumerate() {
        step.request(binding, 1 + i as u64, i)?;
        let expected = step.project(binding, &current)?;
        step.compare(binding, &current, &expected)?;
        current = expected;
    }
    ensure!(
        current == delta.projected,
        "QC rehearsal disagreed with projected result"
    );
    Ok(current)
}

pub(super) fn inserted(binding: &Binding) -> Result<Vec<u8>> {
    let mut grid = catalog_rehearse::blank();
    grid.chains[0].in_portid = 1;
    grid.chains[0].out_portid = 19;
    grid.scene_labels = vec![String::new(); 8];
    insert(binding, grid, |_| true)
}

fn insert(binding: &Binding, mut grid: Preset, includes: impl Fn(u8) -> bool) -> Result<Vec<u8>> {
    for (&column, block) in &binding.blocks {
        if !includes(column) {
            continue;
        }
        let index = usize::from(column);
        let step = Step::Insert(column);
        step.request(binding, 1 + u64::from(column), index)?;
        let before = grid.encode_to_vec();
        grid.chains[0].models[index] = catalog_rehearse::synthetic(block);
        if let Some(menus) = binding.microphones.menus.get(&column) {
            for (&i, menu) in menus {
                grid.chains[0].models[index].params[i]
                    .param_values
                    .fill(ParamValue::from_text(menu.default_key.clone()));
            }
        }
        let trailer = grid.chains[0].models[index]
            .params
            .last_mut()
            .context("missing QC trailer")?;
        trailer.expression = Some(0);
        trailer.expression_min = Some(0.);
        trailer.expression_max = Some(1.);
        trailer.param_values.fill(ParamValue::from_float(0.));
        let bypass = &mut grid.bypass[0].columns[index];
        bypass.scene_mode = Some(false);
        bypass.scenes = vec![Flag { bypass: false }; 8];
        step.compare(binding, &before, &grid.encode_to_vec())?;
    }
    Ok(grid.encode_to_vec())
}

/// Rehearse insertion, a settings pass, one revision and an exact replay
/// entirely on a synthetic serial row. No evidence or permission is created.
pub fn rehearse(catalog: &Catalog, first: &Draft, revision: &Draft) -> Result<Value> {
    let purpose = if catalog.has_model_trials() {
        Purpose::Working
    } else {
        Purpose::Rehearsal
    };
    let source = Binding::new(first, catalog, purpose)?;
    let next = if revision.doc.blocks.len() > source.blocks.len() {
        source.extension(revision, catalog, purpose)?.1
    } else {
        source.continuation(revision, catalog, purpose)?
    };
    let bytes = inserted(&source)?;
    let mut defaults = source.inspect(&bytes, true)?;
    let first = Delta::new(&defaults, &defaults, &defaults, &source, &bytes, None)?;
    let mut working = apply(&source, &first, &bytes)?;
    let mut now = source.inspect(&working, false)?;
    let insertions = next.blocks.len() - source.blocks.len();
    if insertions != 0 {
        working = insert(&next, crate::qc::decode_binary(&working)?, |col| {
            !source.blocks.contains_key(&col)
        })?;
        let added = next.added_defaults(&source, &working)?;
        now.extend(added.clone());
        defaults.extend(added);
    }
    let updated = Delta::new(
        &source.requested(&defaults),
        &now,
        &defaults,
        &next,
        &working,
        None,
    )?;
    let result = apply(&next, &updated, &working)?;
    let read = next.inspect(&result, false)?;
    let repeat = Delta::new(
        &next.requested(&defaults),
        &read,
        &defaults,
        &next,
        &result,
        None,
    )?;
    ensure!(
        repeat.steps.is_empty() && repeat.projected == result,
        "QC rehearsal did not converge"
    );
    let mut wrong = crate::qc::decode_binary(&result)?;
    wrong.chains[0].out_portid = 0;
    let collateral = Delta::observed(&next, &read, &result, &wrong.encode_to_vec()).is_err();
    ensure!(collateral, "rehearsal missed an unrelated routing change");
    Ok(
        json!({"format":"rigzen.tone.catalog.rehearsal","version":1,"mode":"synthetic",
        "insertions":source.blocks.len(),"initial_requests":first.steps.len(),
        "revision_insertions":insertions,"revision_settings_requests":updated.steps.len(),
        "revision_requests":insertions + updated.steps.len(),"repeat_requests":repeat.steps.len(),
        "collateral_rejected":collateral,"device_access":false,"device_writes":0,
        "working_scope_checked":catalog.has_model_trials(),
        "hardware_verified":false,"saved_on_device":false}),
    )
}
