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

#[cfg(test)]
pub(super) fn inserted(binding: &Binding) -> Result<Vec<u8>> {
    let mut grid = blank(binding.draft.doc.routed())?;
    if !binding.draft.doc.routed() {
        // Session replay tests need a complete observation, including the
        // neutral lanes and tempo model omitted by the sparse rehearsal.
        grid = crate::qc::decode_binary(
            &super::super::simulation::neutral_grid("Test", false)?.encode()?,
        )?;
        grid.name.clear();
        grid.chains[0].in_portid = 1;
        grid.chains[0].out_portid = 19;
        grid.scene_labels = vec![String::new(); 8];
    }
    insert(binding, grid, None).map(|(data, _)| data)
}

pub(super) fn blank(linked: bool) -> Result<Preset> {
    let mut grid = if linked {
        let mut neutral = super::super::simulation::neutral_grid("QC test", true)?;
        neutral.rows[0] = neutral.rows[2].clone();
        crate::qc::decode_binary(&neutral.encode()?)?
    } else {
        catalog_rehearse::blank()
    };
    grid.name.clear();
    grid.chains[0].in_portid = 1;
    grid.chains[0].out_portid = 19;
    grid.scene_labels = vec![String::new(); 8];
    Ok(grid)
}

fn insert(
    binding: &Binding,
    mut grid: Preset,
    prior: Option<&Binding>,
) -> Result<(Vec<u8>, usize)> {
    let routes = binding.routes(&grid.encode_to_vec(), prior)?;
    let count = routes.len();
    for (i, action) in routes.into_iter().enumerate() {
        let before = grid.encode_to_vec();
        action.request(i as u64 + 1, 'A')?;
        match &action {
            Action::Ports { row, input, output } => {
                let lane = &mut grid.chains[usize::from(*row)];
                lane.in_portid = *input;
                lane.out_portid = *output;
            }
            Action::Split { row, points } => {
                grid.chains[usize::from(*row)].split_control_points = vec![points.clone()]
            }
            _ => anyhow::bail!("unexpected rehearsal route"),
        }
        Step::route(action, prior).compare(binding, &before, &grid.encode_to_vec())?;
    }
    for (i, column) in binding.insertions(prior).into_iter().enumerate() {
        let block = &binding.blocks[&column];
        let (row, index) = (usize::from(column.row()), usize::from(column.column()));
        let step = Step::Insert(column);
        step.request(binding, 1 + (count + i) as u64, i)?;
        let before = grid.encode_to_vec();
        grid.chains[row].models[index] = catalog_rehearse::synthetic(block);
        binding
            .coupled
            .insert_defaults(column, &mut grid.chains[row].models[index]);
        if let Some(menus) = binding.microphones.menus.get(&column) {
            for (&i, menu) in menus {
                grid.chains[row].models[index].params[i]
                    .param_values
                    .fill(ParamValue::from_text(menu.default_key.clone()));
            }
        }
        let scope = &binding.controls[&column];
        for (&i, &bits) in scope
            .sync_preserve
            .iter()
            .chain(scope.parent_preserve.iter().flat_map(|(_, pins)| pins))
        {
            grid.chains[row].models[index].params[i]
                .param_values
                .fill(ParamValue::from_float(f32::from_bits(bits)));
        }
        let trailer = grid.chains[row].models[index]
            .params
            .last_mut()
            .context("missing QC trailer")?;
        trailer.expression = Some(0);
        trailer.expression_min = Some(0.);
        trailer.expression_max = Some(1.);
        trailer.param_values.fill(ParamValue::from_float(0.));
        let bypass = &mut grid.bypass[row].columns[index];
        bypass.scene_mode = Some(false);
        bypass.scenes = vec![
            Flag {
                bypass: binding.controls[&column].inserted_bypassed
            };
            8
        ];
        step.compare(binding, &before, &grid.encode_to_vec())?;
    }
    Ok((grid.encode_to_vec(), count))
}

/// Rehearse insertion, a settings pass, one revision and an exact replay
/// entirely on a synthetic grid. No evidence or permission is created.
pub fn rehearse(catalog: &Catalog, first: &Draft, revision: &Draft) -> Result<Value> {
    let purpose = if catalog.has_model_trials() {
        Purpose::Working
    } else {
        Purpose::Rehearsal
    };
    let source = Binding::new(first, catalog, purpose)?;
    let extend = revision.doc.blocks.len() > source.blocks.len() || first.changes_routing(revision);
    let next = if extend {
        source.extension(revision, catalog, purpose)?.1
    } else {
        source.continuation(revision, catalog, purpose)?
    };
    let (bytes, initial_routes) = insert(&source, blank(next.draft.doc.routed())?, None)?;
    let mut defaults = source.inspect(&bytes, true)?;
    let first = Delta::new(&defaults, &defaults, &defaults, &source, &bytes, None)?;
    let mut working = apply(&source, &first, &bytes)?;
    let mut now = source.inspect(&working, false)?;
    let insertions = next.blocks.len() - source.blocks.len();
    let mut routing = 0;
    if extend {
        (working, routing) = insert(&next, crate::qc::decode_binary(&working)?, Some(&source))?;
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
        "insertions":source.blocks.len(),"initial_routing_requests":initial_routes,"initial_requests":first.steps.len()+initial_routes,
        "revision_insertions":insertions,"revision_settings_requests":updated.steps.len(),
        "revision_routing_requests":routing,"revision_requests":routing+insertions + updated.steps.len(),"repeat_requests":repeat.steps.len(),
        "collateral_rejected":collateral,"device_access":false,"device_writes":0,
        "working_scope_checked":catalog.has_model_trials(),
        "hardware_verified":false,"saved_on_device":false}),
    )
}
