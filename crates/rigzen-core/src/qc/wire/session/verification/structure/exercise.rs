//! The preview, synthetic rehearsal, executor and journal replay derive
//! one immutable sequence. A failed check never initiates a recovery write.
use super::*;
use crate::qc::{preset::Flag, source::install::isolated_insertion};
use strict::Action;

const SOURCE: u32 = 10;
const ALTERNATIVE: u32 = 4003;
const SENTINEL: u32 = 16005;
const ROW: u8 = 2;
const AT: u8 = 2;
const EMPTY: u8 = 4;

#[derive(Clone, Copy, Serialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub(in crate::qc::wire::session::verification) enum Task {
    Insert { column: u8, id: u32 },
    Change { change: Change },
    Select { position: u8 },
}

impl StructuralTest {
    pub(in crate::qc::wire::session::verification) fn models(self) -> &'static [u32] {
        match self {
            Self::Replace => &[SENTINEL, SOURCE, ALTERNATIVE],
            _ => &[SENTINEL, SOURCE],
        }
    }
}

fn tasks(plan: &VerificationPlan) -> Result<Vec<Task>> {
    let kind = plan.structure.context("missing QC structural test")?;
    let mut steps = vec![];
    let change = |change| Task::Change { change };
    let spare = Task::Select {
        position: plan.spare,
    };
    let insert = Task::Insert {
        column: AT,
        id: SOURCE,
    };
    if kind == StructuralTest::Replace {
        // Observe the alternate model in the very same column, as a
        // normal insertion. Clear it by selecting the verified spare.
        steps.push(Task::Insert {
            column: AT,
            id: ALTERNATIVE,
        });
        steps.push(spare);
    }
    steps.push(Task::Insert {
        column: 0,
        id: SENTINEL,
    });
    steps.push(insert);
    match kind {
        StructuralTest::Remove => {
            steps.push(change(Change::Remove {
                column: AT,
                id: SOURCE,
            }));
            steps.push(insert);
        }
        StructuralTest::Replace => {
            for (before, after) in [(SOURCE, ALTERNATIVE), (ALTERNATIVE, SOURCE)] {
                steps.push(change(Change::Replace {
                    column: AT,
                    before,
                    after,
                }));
            }
        }
        StructuralTest::Move => {
            for (from, to) in [(AT, EMPTY), (EMPTY, AT)] {
                steps.push(change(Change::Move {
                    from,
                    to,
                    id: SOURCE,
                }));
            }
        }
    }
    if kind != StructuralTest::Replace {
        steps.push(spare);
    }
    steps.push(Task::Select {
        position: plan.source.position(),
    });
    Ok(steps)
}

impl Action for Task {
    const INTENT: &'static str = "structural_trial";
    const OBSERVATION: &'static str = "structural_readback";
    fn selection(self) -> Option<u8> {
        if let Self::Select { position } = self {
            Some(position)
        } else {
            None
        }
    }
    fn packet(self, id: u64, grid: &[u8]) -> Result<(u16, Vec<u8>)> {
        match self {
            Self::Change { change } => request(id, ROW, change, grid),
            Self::Insert { column, id: model } => {
                eligible(&checked(grid, ROW)?, ROW, column, 0)?;
                Ok((wire::GRID, isolated_insertion(id, column, model)?))
            }
            Self::Select { .. } => anyhow::bail!("expected a QC structural edit"),
        }
    }
}

fn trial(plan: &VerificationPlan, id: u32) -> Result<&Trial> {
    plan.trials
        .iter()
        .find(|t| t.id == id)
        .context("missing QC structural model")
}

fn verify(plan: &VerificationPlan, task: Task, old: &[u8], new: &[u8]) -> Result<()> {
    match task {
        Task::Insert { column, id } => {
            native::inserted_at(old, new, trial(plan, id)?, column.into())?;
            eligible(&checked(new, ROW)?, ROW, column, id)?;
        }
        Task::Change { change } => {
            let replacement = if let Change::Replace { after, .. } = change {
                Some(trial(plan, after)?)
            } else {
                None
            };
            compare(ROW, change, old, new, replacement)?;
        }
        Task::Select { .. } => anyhow::bail!("unexpected selection"),
    }
    Ok(())
}

fn simulate(plan: &VerificationPlan, steps: &[Task]) -> Result<usize> {
    let mut grid = rehearse::blank();
    let mut count = 0;
    for &task in steps {
        if matches!(task, Task::Select { .. }) {
            grid = rehearse::blank();
            continue;
        }
        let old = grid.encode_to_vec();
        task.packet(u64::MAX, &old)?;
        count += 1;
        let models = &mut grid.chains[ROW as usize].models;
        let bypass = &mut grid.bypass[ROW as usize].columns;
        match task {
            Task::Insert { column, id }
            | Task::Change {
                change:
                    Change::Replace {
                        column, after: id, ..
                    },
            } => {
                models[column as usize] = rehearse::synthetic(trial(plan, id)?);
                let mask = &mut bypass[column as usize];
                mask.scenes = vec![Flag { bypass: false }; 8];
                mask.scene_mode = Some(false);
            }
            Task::Change {
                change: Change::Move { from, to, .. },
            } => {
                models.swap(from as usize, to as usize);
                bypass.swap(from as usize, to as usize);
            }
            Task::Change {
                change: Change::Remove { column, .. },
            } => {
                models[column as usize] = Default::default();
                bypass[column as usize] = Default::default();
            }
            Task::Select { .. } => unreachable!(),
        }
        verify(plan, task, &old, &grid.encode_to_vec())?;
    }
    Ok(count)
}

pub(in crate::qc::wire::session::verification) fn review(
    plan: &VerificationPlan,
    kind: StructuralTest,
) -> Result<Value> {
    let initial = checked(plan.source.working_grid(), ROW)?;
    for c in [0, AT, EMPTY] {
        eligible(&initial, ROW, c, 0)?;
    }
    ensure!(
        plan.trials.iter().all(|t| !t.plugin && t.assets.is_empty()),
        "structural trials require standard QC models"
    );
    let sequence = tasks(plan)?;
    let requests = simulate(plan, &sequence)?;
    Ok(json!({"format":FORMAT,"version":1,"operation":kind,
        "firmware":crate::firmware::COROS,"catalog_sha256":plan.review()["catalog_sha256"],
        "start":plan.source.report(false)?,"alternate":plan.spare,"isolation":plan.isolation,
        "disconnected_row":3,"sentinel":{"at":"R3C1","model":SENTINEL},
        "subject":{"at":"R3C3","model":SOURCE},
        "move_target":(kind==StructuralTest::Move).then_some("R3C5"),
        "replacement":(kind==StructuralTest::Replace).then_some(ALTERNATIVE),
        "model_ids":kind.models(),"steps_zero_based":sequence,"grid_requests":requests,"selection_requests":2,
        "rehearsal":{"mode":"synthetic","device_access":false,"request_encodings":requests},
        "saved_preset_writes":0,"audio_playback":false,"asset_selection":false,"port_writes":0,
        "method":"Verify one reversible edit on disconnected row 3 with an unchanged neighboring model. Return to the original clean blank. Stop on any mismatch without retry."}))
}

pub(in crate::qc::wire::session::verification) fn exercise(
    plan: &VerificationPlan,
    mut execute: impl FnMut(Task, u8, &[u8], bool) -> Result<Vec<u8>>,
) -> Result<Value> {
    let mut current = plan.source.working_grid().to_vec();
    let mut pos = plan.source.position();
    let mut dirty = false;
    let mut sentinel = None;
    let mut subject = None;
    let mut reference = None;
    for task in tasks(plan)? {
        if !matches!(task, Task::Select { .. }) {
            task.packet(u64::MAX, &current)?;
        }
        let after = execute(task, pos, &current, dirty)?;
        if let Task::Select { position } = task {
            strict::blank(plan, position, &after)?;
            checked(&after, ROW)?;
            pos = position;
            dirty = false;
        } else {
            verify(plan, task, &current, &after)?;
            dirty = true;
            match task {
                Task::Insert {
                    id: ALTERNATIVE, ..
                } => reference = Some(after.clone()),
                Task::Insert { id: SENTINEL, .. } => sentinel = Some(after.clone()),
                Task::Insert { id: SOURCE, .. } if subject.is_none() => {
                    subject = Some(after.clone())
                }
                Task::Change {
                    change: Change::Move { to: EMPTY, .. },
                } => {} // exact exchange already checked
                _ => {
                    let expected = match task {
                        Task::Change {
                            change: Change::Remove { .. },
                        } => sentinel.as_deref(),
                        Task::Change {
                            change:
                                Change::Replace {
                                    after: ALTERNATIVE, ..
                                },
                        } => reference.as_deref(),
                        _ => subject.as_deref(),
                    }
                    .context("missing QC structural baseline")?;
                    ensure!(
                        native::cell_at(expected, ROW.into(), AT.into())?
                            == native::cell_at(&after, ROW.into(), AT.into())?,
                        "QC structural readback differs from original cell and bypass bytes"
                    );
                }
            }
        }
        current = after;
    }
    ensure!(
        !dirty && pos == plan.source.position() && current == plan.source.working_grid(),
        "QC structural verification did not restore the exact clean blank"
    );
    Ok(
        json!({"format":"rigzen.qc.structure-verification.result","version":1,
        "plan_id":plan.approval,"operation":plan.structure,"firmware":crate::firmware::COROS,
        "catalog_sha256":plan.review()["catalog_sha256"],"grid_requests":plan.review()["grid_requests"],
        "selection_requests":2,"cell_restored":true,"sentinel_unchanged":true,
        "returned_to_start":true,"clean_blank":true,"directory_unchanged":true,
        "saved_preset_writes":0,"audio_playback":false,"audio_verified":false}),
    )
}
