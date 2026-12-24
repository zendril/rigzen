//! A single measured scene assignment. Rebuild every packet and require
//! the exact full grid after each step, including all seven untouched scenes.
mod batch;
mod bypass;
mod two_switch;
use super::{strict::Action, *};
use crate::qc::{
    Catalog,
    source::install::{catalog_assign, catalog_scalar, isolated_bypass, test_insertion},
    wire::GRID,
};
pub(super) use two_switch::TWO_SWITCH;

pub(super) const FORMAT: &str = "rigzen.qc.scene-control";
#[derive(Clone, Copy, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(super) enum Step {
    Insert { model: u32 },
    Assign { index: usize },
    SceneA { index: usize, bits: u32 },
    SharedParent { index: usize, bits: u32 },
    SharedChild { index: usize, bits: u32 },
    AssignBypass { index: usize },
    BypassA { model: u32, bypassed: bool },
    Select { position: u8 },
}
impl Action for Step {
    const INTENT: &'static str = "scene_control_trial";
    const OBSERVATION: &'static str = "scene_control_readback";
    fn selection(self) -> Option<u8> {
        if let Self::Select { position } = self {
            Some(position)
        } else {
            None
        }
    }
    fn packet(self, id: u64, _grid: &[u8]) -> Result<(u16, Vec<u8>)> {
        Ok((
            GRID,
            match self {
                Self::Insert { model } => test_insertion(id, model)?,
                Self::Assign { index } | Self::AssignBypass { index } => {
                    catalog_assign(id, 2, 0, index)?
                }
                Self::BypassA { model, bypassed } => isolated_bypass(id, 0, model, bypassed)?,
                Self::SceneA { index, bits }
                | Self::SharedChild { index, bits }
                | Self::SharedParent { index, bits } => {
                    catalog_scalar(id, 2, 0, index, f32::from_bits(bits))?
                }
                Self::Select { .. } => anyhow::bail!("unexpected selection in scene trial"),
            },
        ))
    }
}

fn cycle(
    model: u32,
    index: usize,
    target: f32,
    insertion: &[u8],
    mut check: impl FnMut(Step, &[u8], &[u8]) -> Result<()>,
) -> Result<Vec<u8>> {
    let table = compare::numeric_table(insertion, 2, 0, model, index, false)?;
    let mode = table.mode.context("no scene mode field")?;
    ensure!(
        insertion[mode.clone()] == [0]
            && table.values[0] != target
            && (0.0..=1.0).contains(&target),
        "invalid scene trial starting value"
    );
    let mut assigned = insertion.to_vec();
    assigned[mode.start] = 1;
    let scoped = compare::numeric_table(&assigned, 2, 0, model, index, true)?;
    let mut adjusted = assigned.clone();
    adjusted[scoped.leaves[0].clone()].copy_from_slice(&target.to_le_bytes());
    let previous = table.values[0].to_bits();
    check(Step::Assign { index }, insertion, &assigned)?;
    check(
        Step::SceneA {
            index,
            bits: target.to_bits(),
        },
        &assigned,
        &adjusted,
    )?;
    check(
        Step::SceneA {
            index,
            bits: previous,
        },
        &adjusted,
        &assigned,
    )?;
    Ok(assigned)
}

pub(super) fn review(plan: &VerificationPlan) -> Result<Value> {
    let trial = &plan.trials[0];
    let [p] = trial.probes.as_slice() else {
        anyhow::bail!("use one eligible continuous QC control by its exact shared key")
    };
    let mut grid = rehearse::blank();
    let blank = grid.encode_to_vec();
    Step::Insert { model: trial.id }.packet(u64::MAX, &blank)?;
    grid.chains[2].models[0] = rehearse::synthetic(trial);
    let insertion = grid.encode_to_vec();
    compare::inserted(&blank, &insertion, trial)?;
    cycle(trial.id, p.index, p.target, &insertion, |task, old, _| {
        task.packet(u64::MAX, old)?;
        Ok(())
    })?;
    Ok(
        json!({"format":FORMAT,"version":1,"firmware":crate::firmware::COROS,
        "model":trial.id,"key":p.key,"index":p.index,"from":p.declared,"to":p.display,
        "start":plan.source.report(false)?,"alternate":plan.spare,"isolation":plan.isolation,
        "catalog_sha256":plan.review()["catalog_sha256"],"cell":"R3C1","disconnected_row":true,
        "grid_requests":4,"scene":"A","selection_requests":2,"saved_preset_writes":0,"port_writes":0,"audio_playback":false,
        "method":"Assign one numeric setting on the isolated row, change only scene A, reverse the value and discard this assignment by returning through the other blank."}),
    )
}

// Preview replay and connected execution must choose the same guarded
// batch. The legacy single-control path only supports version 1.
fn is_batch(review: &Value) -> Result<bool> {
    match review["version"].as_u64() {
        Some(1) => Ok(false),
        Some(2..=4 | 12 | 13 | 16 | 20 | 22..=26) => Ok(true),
        _ => anyhow::bail!("unsupported QC scene trial version"),
    }
}

pub(super) fn exercise(
    plan: &VerificationPlan,
    mut execute: impl FnMut(Step, u8, &[u8], bool) -> Result<Vec<u8>>,
) -> Result<Value> {
    if plan.review()["format"] == TWO_SWITCH {
        return two_switch::exercise(plan, execute).map(|(result, _)| result);
    }
    if is_batch(plan.review())? {
        return batch::exercise(plan, execute);
    }
    let start = plan.source.position();
    let before = plan.source.working_grid();
    let trial = &plan.trials[0];
    let p = &trial.probes[0];
    let inserted = execute(Step::Insert { model: trial.id }, start, before, false)?;
    compare::inserted(before, &inserted, trial)?;
    let actual = compare::numeric_table(&inserted, 2, 0, trial.id, p.index, false)?.values[0];
    ensure!(
        p.matches_insertion(actual),
        "scene trial insertion differs from declaration"
    );
    let assigned = cycle(
        trial.id,
        p.index,
        p.target,
        &inserted,
        |task, old, expected| {
            ensure!(
                execute(task, start, old, true)? == expected,
                "QC scene trial changed an unexpected value or scope"
            );
            Ok(())
        },
    )?;
    let alternate = execute(
        Step::Select {
            position: plan.spare,
        },
        start,
        &assigned,
        true,
    )?;
    strict::blank(plan, plan.spare, &alternate)?;
    ensure!(
        execute(
            Step::Select { position: start },
            plan.spare,
            &alternate,
            false
        )? == before,
        "scene trial did not return to exact blank"
    );
    Ok(
        json!({"format":"rigzen.qc.scene-control.result","version":1,"plan_id":plan.approval,
        "model":trial.id,"key":p.key,"index":p.index,"initial_bits":actual.to_bits(),"changed_scene":"A",
        "other_scenes_preserved":7,"value_restored":true,"clean_blank":true,"returned_to_start":true,
        "directory_unchanged":true,"saved_preset_writes":0,"audio_playback":false}),
    )
}

pub(super) fn replay(
    catalog: &mut Catalog,
    source: VacantGrid,
    preview: &Value,
    journal: &[u8],
    read: impl FnMut(usize) -> Result<Vec<u8>>,
) -> Result<()> {
    if preview["format"] == TWO_SWITCH {
        return two_switch::replay(catalog, source, preview, journal, read);
    }
    ensure!(
        (preview["kind"] == "sync") == (preview["version"] == 16),
        "QC SYNC requires an independent v16 scene trial"
    );
    ensure!(
        (preview["kind"] == "sync-group") == (preview["version"] == 20),
        "require an independent v20 SYNC group trial"
    );
    ensure!(
        matches!(
            preview["kind"].as_str(),
            Some("hidden-room" | "hidden-effects")
        ) == (preview["version"] == 22),
        "require an independent v22 measured scene trial"
    );
    ensure!(
        (preview["kind"] == "parent-switch") == (preview["version"] == 23),
        "require an independent v23 parent switch trial"
    );
    ensure!(
        (preview["kind"] == "alternate-parent") == (preview["version"] == 26),
        "require an independent v26 alternate parent trial"
    );
    ensure!(
        (preview["kind"] == "fixed-parents") == (preview["version"] == 24),
        "require an independent v24 fixed-parent trial"
    );
    ensure!(
        (preview["kind"] == "cabinet-phi") == (preview["version"] == 25),
        "require an independent v25 cabinet polarity trial"
    );
    if is_batch(preview)? {
        return batch::replay(catalog, source, preview, journal, read);
    }
    let model = serde_json::from_value(preview["model"].clone())?;
    let plan = VerificationPlan::scene_control(
        source,
        serde_json::from_value(preview["alternate"].clone())?,
        model,
        preview["key"].as_str().context("missing scene trial key")?,
        serde_json::from_value(preview["isolation"].clone())?,
    )?;
    let digest = catalog.target_sha()?;
    ensure!(
        plan.review()["catalog_sha256"] == digest,
        "QC scene trial declarations differ"
    );
    let mut log = strict::Replay::new(&plan, preview, journal, read)?;
    let result = exercise(&plan, |step, pos, old, dirty| {
        log.step(step, pos, old, dirty)
    })?;
    log.finish(result)?;
    catalog.record_scene_trial(
        &digest,
        plan.source.device(),
        model,
        plan.trials[0].probes[0].index,
    )
}
