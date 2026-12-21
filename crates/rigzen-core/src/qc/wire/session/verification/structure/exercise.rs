//! The preview, synthetic rehearsal, executor and journal replay derive
//! one immutable sequence. A failed check never initiates a recovery write.
use super::*;
use crate::qc::{
    preset::Flag,
    source::install::{isolated_row_insertion, isolated_split},
};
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
    Split,
    Insert {
        #[serde(skip_serializing_if = "Option::is_none")]
        row: Option<u8>,
        column: u8,
        id: u32,
    },
    Change {
        #[serde(skip_serializing_if = "Option::is_none")]
        row: Option<u8>,
        change: Change,
    },
    Select {
        position: u8,
    },
}

impl StructuralTest {
    pub(in crate::qc::wire::session::verification) fn models(self) -> &'static [u32] {
        match self {
            Self::Replace => &[SENTINEL, SOURCE, ALTERNATIVE],
            _ => &[SENTINEL, SOURCE],
        }
    }
}

fn tasks(plan: &VerificationPlan, parallel: bool) -> Result<Vec<Task>> {
    let kind = plan.structure.context("missing QC structural test")?;
    let mut steps = vec![];
    let spare = Task::Select {
        position: plan.spare,
    };
    // Absent row keeps the original disconnected-row approval and journal
    // byte-for-byte. A parallel receipt must include both addressed lanes.
    let rows: &[Option<u8>] = if parallel {
        &[Some(2), Some(3)]
    } else {
        &[None]
    };
    let setup = |steps: &mut Vec<Task>| {
        if parallel {
            steps.push(Task::Split);
        }
        for &row in rows {
            steps.push(Task::Insert {
                row,
                column: u8::from(parallel),
                id: SENTINEL,
            });
        }
    };
    if kind == StructuralTest::Replace {
        if parallel {
            setup(&mut steps);
        }
        for &row in rows {
            steps.push(Task::Insert {
                row,
                column: AT,
                id: ALTERNATIVE,
            });
        }
        steps.push(spare);
    }
    setup(&mut steps);
    for &row in rows {
        let insert = Task::Insert {
            row,
            column: AT,
            id: SOURCE,
        };
        let change = |change| Task::Change { row, change };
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
    }
    if kind != StructuralTest::Replace {
        steps.push(spare);
    }
    steps.push(Task::Select {
        position: plan.source.position(),
    });
    Ok(steps)
}

impl Task {
    fn address(self) -> (u8, Scope<'static>) {
        match self {
            Self::Insert { row: Some(row), .. } | Self::Change { row: Some(row), .. } => {
                (row, Scope::DisconnectedPair)
            }
            _ => (ROW, Scope::Serial),
        }
    }
}

fn before_split(grid: &[u8]) -> Result<()> {
    let p = Scope::Serial.checked(grid, ROW)?;
    native::require_split(grid, 0, &NEUTRAL)?;
    native::require_split(grid, 2, &NEUTRAL)?;
    ensure!(
        matches!(
            (p.chains[0].in_portid, p.chains[0].out_portid),
            (0, 0) | (1, 19)
        ) && p.chains[1..]
            .iter()
            .all(|r| r.in_portid == 0 && r.out_portid == 0)
            && p.chains[1].split_control_points.is_empty()
            && p.chains[3].split_control_points.is_empty()
            && p.chains.iter().all(|r| r
                .split_bypass
                .iter()
                .chain(&r.mix_bypass)
                .all(|f| !f.bypass)),
        "expected a disconnected QC row pair and enabled lanes"
    );
    for row in [2, 3] {
        for column in [1, AT, EMPTY] {
            eligible(&p, row, column, 0)?;
        }
    }
    Ok(())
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
        let (row, scope) = self.address();
        match self {
            Self::Split => {
                before_split(grid)?;
                isolated_split(id, PAIR)
            }
            Self::Change { row: None, change } => request(id, ROW, change, grid),
            Self::Change { change, .. } => scope.request(id, row, change, grid),
            Self::Insert {
                column, id: model, ..
            } => {
                eligible(&scope.checked(grid, row)?, row, column, 0)?;
                Ok((wire::GRID, isolated_row_insertion(id, row, column, model)?))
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
    let (row, scope) = task.address();
    match task {
        Task::Split => {
            native::route(old, new, ROW.into(), None, Some((&NEUTRAL, &PAIR)))?;
            Scope::DisconnectedPair.checked(new, ROW)?;
        }
        Task::Insert { column, id, .. } => {
            native::insertion(
                old,
                new,
                trial(plan, id)?,
                row.into(),
                column.into(),
                (0, 0),
            )?;
            let p = scope.checked(new, row)?;
            eligible(&p, row, column, id)?;
            if matches!(scope, Scope::DisconnectedPair) && id == SENTINEL {
                ensure!(
                    p.bypass[usize::from(row)].columns[usize::from(column)]
                        .scenes
                        .iter()
                        .all(|s| !s.bypass),
                    "inactive QC branch sentinel"
                );
            }
        }
        Task::Change { change, .. } => {
            let replacement = if let Change::Replace { after, .. } = change {
                Some(trial(plan, after)?)
            } else {
                None
            };
            if matches!(scope, Scope::Serial) {
                compare(row, change, old, new, replacement)?;
            } else {
                scope.compare(row, change, old, new, replacement)?;
            }
        }
        Task::Select { .. } => anyhow::bail!("unexpected selection"),
    }
    Ok(())
}

fn simulate(plan: &VerificationPlan, steps: &[Task]) -> Result<usize> {
    let blank = || {
        let mut grid = rehearse::blank();
        for row in [0, 2] {
            grid.chains[row].split_control_points = vec![NEUTRAL];
        }
        grid
    };
    let mut grid = blank();
    let mut count = 0;
    for &task in steps {
        if matches!(task, Task::Select { .. }) {
            grid = blank();
            continue;
        }
        let old = grid.encode_to_vec();
        task.packet(u64::MAX, &old)?;
        count += 1;
        let row = usize::from(task.address().0);
        let models = &mut grid.chains[row].models;
        let bypass = &mut grid.bypass[row].columns;
        match task {
            Task::Split => grid.chains[2].split_control_points = vec![PAIR],
            Task::Insert { column, id, .. }
            | Task::Change {
                change:
                    Change::Replace {
                        column, after: id, ..
                    },
                ..
            } => {
                models[column as usize] = rehearse::synthetic(trial(plan, id)?);
                let mask = &mut bypass[column as usize];
                mask.scenes = vec![Flag { bypass: false }; 8];
                mask.scene_mode = Some(false);
            }
            Task::Change {
                change: Change::Move { from, to, .. },
                ..
            } => {
                models.swap(from as usize, to as usize);
                bypass.swap(from as usize, to as usize);
            }
            Task::Change {
                change: Change::Remove { column, .. },
                ..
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
    parallel: bool,
) -> Result<Value> {
    let initial = Scope::Serial.checked(plan.source.working_grid(), ROW)?;
    if parallel {
        before_split(plan.source.working_grid())?;
    }
    for c in [0, AT, EMPTY] {
        eligible(&initial, ROW, c, 0)?;
    }
    ensure!(
        plan.trials.iter().all(|t| !t.plugin && t.assets.is_empty()),
        "structural trials require standard QC models"
    );
    let sequence = tasks(plan, parallel)?;
    let requests = simulate(plan, &sequence)?;
    if parallel {
        return Ok(json!({"format":FORMAT,"version":2,"operation":kind,
            "firmware":crate::firmware::COROS,"catalog_sha256":plan.review()["catalog_sha256"],
            "start":plan.source.report(false)?,"alternate":plan.spare,"isolation":plan.isolation,
            "disconnected_rows":[3,4],"parallel":{"split":2,"merge":5},
            "sentinels":{"at":["R3C2","R4C2"],"model":SENTINEL},
            "subjects":{"at":["R3C3","R4C3"],"model":SOURCE},
            "move_targets":(kind==StructuralTest::Move).then_some(["R3C5","R4C5"]),
            "replacement":(kind==StructuralTest::Replace).then_some(ALTERNATIVE),
            "model_ids":kind.models(),"steps_zero_based":sequence,"grid_requests":requests,"selection_requests":2,
            "rehearsal":{"mode":"synthetic","device_access":false,"request_encodings":requests},
            "saved_preset_writes":0,"audio_playback":false,"asset_selection":false,"port_writes":0,
            "method":"Set a disconnected split on rows 3 and 4. Verify and reverse one edit on each branch. Preserve both sentinels and return to the exact clean blank. Stop on any mismatch without retry."}));
    }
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
    let mut sentinel = [None, None];
    let mut subject = [None, None];
    let mut reference = [None, None];
    let parallel = plan.review()["version"] == 2;
    for task in tasks(plan, parallel)? {
        if !matches!(task, Task::Select { .. }) {
            task.packet(u64::MAX, &current)?;
        }
        let after = execute(task, pos, &current, dirty)?;
        if let Task::Select { position } = task {
            strict::blank(plan, position, &after)?;
            Scope::Serial.checked(&after, ROW)?;
            pos = position;
            dirty = false;
        } else {
            verify(plan, task, &current, &after)?;
            dirty = true;
            let row = usize::from(task.address().0);
            let lane = row - usize::from(ROW);
            match task {
                Task::Split => {}
                Task::Insert {
                    id: ALTERNATIVE, ..
                } => reference[lane] = Some(after.clone()),
                Task::Insert { id: SENTINEL, .. } => sentinel[lane] = Some(after.clone()),
                Task::Insert { id: SOURCE, .. } if subject[lane].is_none() => {
                    subject[lane] = Some(after.clone())
                }
                Task::Change {
                    change: Change::Move { to: EMPTY, .. },
                    ..
                } => {} // exact exchange already checked
                _ => {
                    let expected = match task {
                        Task::Change {
                            change: Change::Remove { .. },
                            ..
                        } => sentinel[lane].as_deref(),
                        Task::Change {
                            change:
                                Change::Replace {
                                    after: ALTERNATIVE, ..
                                },
                            ..
                        } => reference[lane].as_deref(),
                        _ => subject[lane].as_deref(),
                    }
                    .context("missing QC structural baseline")?;
                    ensure!(
                        native::cell_at(expected, row, AT.into())?
                            == native::cell_at(&after, row, AT.into())?,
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
        json!({"format":"rigzen.qc.structure-verification.result","version":plan.review()["version"],
        "plan_id":plan.approval,"operation":plan.structure,"firmware":crate::firmware::COROS,
        "catalog_sha256":plan.review()["catalog_sha256"],"grid_requests":plan.review()["grid_requests"],
        "selection_requests":2,"cell_restored":true,"sentinel_unchanged":true,
        "returned_to_start":true,"clean_blank":true,"directory_unchanged":true,
        "saved_preset_writes":0,"audio_playback":false,"audio_verified":false}),
    )
}
