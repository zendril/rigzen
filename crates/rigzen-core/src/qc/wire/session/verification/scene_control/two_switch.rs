//! One dependent field, two shared prerequisites and a complete journal.
//! Rehearse the entire transition on the fresh insertion before touching
//! the first switch. Scene trials additionally need the exact shared proof.
use super::*;
use crate::qc::{
    preset::ParamValue,
    source::repository::{Measurement, Trial},
};

pub(in crate::qc::wire::session::verification) const TWO_SWITCH: &str = "rigzen.qc.two-switch";

impl VerificationPlan {
    pub fn two_switch(
        source: VacantGrid,
        spare: u8,
        id: u32,
        key: &str,
        scene: bool,
        isolation: Isolation,
        book: &Catalog,
    ) -> Result<Self> {
        let mut plan = Self::new(source, spare, &[id], 0, false, isolation)?;
        book.check_trial_device(plan.source.device())?;
        ensure!(
            book.target_sha()?
                == Catalog::from_target(plan.source.target_data().1)?.target_sha()?,
            "different QC two-switch declarations"
        );
        let (trial, v6, v15) = book.two_switch_trial(id, key, scene)?;
        let p = &trial.probes[0];
        let mut grid = rehearse::blank();
        let blank = grid.encode_to_vec();
        Step::Insert { model: id }.packet(u64::MAX, &blank)?;
        let mut block = rehearse::synthetic(&trial);
        for gate in p.gate.iter().chain(&p.second_gate) {
            block.params[gate.index]
                .param_values
                .fill(ParamValue::from_float(gate.initial));
        }
        grid.chains[2].models[0] = block;
        let inserted = grid.encode_to_vec();
        compare::inserted(&blank, &inserted, &trial)?;
        let mut writes = 0;
        project(&trial, &inserted, scene, |task, old, _| {
            task.packet(u64::MAX, old)?;
            writes += 1;
            Ok(())
        })?;
        let review = json!({"format":TWO_SWITCH,"version":15,"firmware":crate::firmware::COROS,
            "start":plan.source.report(false)?,"alternate":plan.spare,"isolation":isolation,
            "catalog_sha256":book.target_sha()?,"model":id,"key":key,"control":p,
            "requires_v6_plan":v6,"requires_shared_plan":v15,"cell":"R3C1","disconnected_row":true,
            "scene_trial":scene,"controls":1,"grid_requests":writes+1,"selection_requests":2,
            "shared_parent_writes":writes-if scene{3}else{2},"saved_preset_writes":0,"port_writes":0,"audio_playback":false,
            "bypass_writes":0,"asset_selection":false,"looper_transport":false,
            "method":if scene{"Verify both shared switches. Activate them if needed, assign the child, change only A and reverse it. Restore the switches in reverse order and clear the assignment through the other verified blank."}
                else{"Verify both shared switches. Activate them if needed, change and restore the shared child. Restore the switches in reverse order. Check the full insertion before returning through the other verified blank."}
        });
        plan.trials = vec![trial];
        plan.complete_trial(review)
    }
}

fn project(
    trial: &Trial,
    inserted: &[u8],
    scene: bool,
    mut check: impl FnMut(Step, &[u8], &[u8]) -> Result<()>,
) -> Result<Vec<u8>> {
    let model = trial.id;
    let [child] = trial.probes.as_slice() else {
        anyhow::bail!("choose one two-switch field")
    };
    let gates = [
        child.gate.as_ref().context("missing first prerequisite")?,
        child
            .second_gate
            .as_ref()
            .context("missing second prerequisite")?,
    ];
    ensure!(
        gates[0].index != gates[1].index && gates.iter().all(|g| g.index != child.index),
        "overlapping QC prerequisites"
    );
    let pinned = child.measured_start.context("unmeasured QC child")?;
    let verify = |grid: &[u8], index: usize, expected: f32| -> Result<()> {
        let table = compare::numeric_table(grid, 2, 0, model, index, false)?;
        table.require_shared(grid)?;
        ensure!(
            table.values[0].to_bits() == expected.to_bits(),
            "two-switch QC insertion or scope changed for {model} field {index}"
        );
        Ok(())
    };
    verify(inserted, child.index, pinned)?;
    for gate in gates {
        verify(inserted, gate.index, gate.initial)?;
    }
    let mut grid = inserted.to_vec();
    for gate in gates {
        if gate.initial != gate.required {
            let (_, next) = compare::scalar(&grid, model, gate.index, gate.required)?;
            check(
                Step::SharedParent {
                    index: gate.index,
                    bits: gate.required.to_bits(),
                },
                &grid,
                &next,
            )?;
            grid = next;
        }
    }
    for gate in gates {
        verify(&grid, gate.index, gate.required)?;
    }
    let mut expected = inserted.to_vec();
    let index = child.index;
    if scene {
        grid = cycle(model, index, child.target, &grid, &mut check)?;
        let mode = compare::numeric_table(inserted, 2, 0, model, index, false)?
            .mode
            .context("missing QC assignment flag")?;
        expected[mode.start] = 1;
    } else {
        let (initial, edited) = compare::scalar(&grid, model, index, child.target)?;
        let (changed, restored) = compare::scalar(&edited, model, index, pinned)?;
        ensure!(
            initial.to_bits() == pinned.to_bits()
                && changed.to_bits() == child.target.to_bits()
                && edited != grid
                && restored == grid,
            "QC two-switch child cannot be reversed"
        );
        check(
            Step::SharedChild {
                index,
                bits: child.target.to_bits(),
            },
            &grid,
            &edited,
        )?;
        check(
            Step::SharedChild {
                index,
                bits: pinned.to_bits(),
            },
            &edited,
            &restored,
        )?;
    }
    for gate in gates.into_iter().rev() {
        if gate.initial != gate.required {
            verify(&grid, gate.index, gate.required)?;
            let (_, restored) = compare::scalar(&grid, model, gate.index, gate.initial)?;
            check(
                Step::SharedParent {
                    index: gate.index,
                    bits: gate.initial.to_bits(),
                },
                &grid,
                &restored,
            )?;
            grid = restored;
        }
    }
    ensure!(
        grid == expected,
        "QC two-switch reversal changed the insertion"
    );
    Ok(grid)
}

pub(super) fn exercise(
    plan: &VerificationPlan,
    mut execute: impl FnMut(Step, u8, &[u8], bool) -> Result<Vec<u8>>,
) -> Result<(Value, Vec<u8>)> {
    let start = plan.source.position();
    let before = plan.source.working_grid();
    let trial = &plan.trials[0];
    let scene = plan.review()["scene_trial"] == true;
    let inserted = execute(Step::Insert { model: trial.id }, start, before, false)?;
    compare::inserted(before, &inserted, trial)?;
    project(trial, &inserted, scene, |task, old, _| {
        task.packet(u64::MAX, old).map(|_| ())
    })?;
    let restored = project(trial, &inserted, scene, |task, old, expected| {
        ensure!(
            execute(task, start, old, true)? == expected,
            "QC two-switch trial changed an unexpected value or scope"
        );
        Ok(())
    })?;
    let alternate = execute(
        Step::Select {
            position: plan.spare,
        },
        start,
        &restored,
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
        "QC two-switch trial did not return to its exact blank"
    );
    Ok((
        json!({"format":"rigzen.qc.two-switch.result","version":15,"plan_id":plan.approval,
        "model":trial.id,"key":trial.probes[0].key,"scene_trial":scene,
        "shared_parameters_verified":usize::from(!scene),"scene_parameters_verified":usize::from(scene),
        "value_restored":true,"shared_parents_restored":true,"clean_blank":true,"returned_to_start":true,
        "directory_unchanged":true,"saved_preset_writes":0,"audio_playback":false}),
        inserted,
    ))
}

pub(super) fn replay(
    book: &mut Catalog,
    source: VacantGrid,
    preview: &Value,
    journal: &[u8],
    read: impl FnMut(usize) -> Result<Vec<u8>>,
) -> Result<()> {
    let model = serde_json::from_value(preview["model"].clone())?;
    let scene = serde_json::from_value(preview["scene_trial"].clone())?;
    let plan = VerificationPlan::two_switch(
        source,
        serde_json::from_value(preview["alternate"].clone())?,
        model,
        preview["key"]
            .as_str()
            .context("missing QC two-switch key")?,
        scene,
        serde_json::from_value(preview["isolation"].clone())?,
        book,
    )?;
    let mut log = strict::Replay::new(&plan, preview, journal, read)?;
    let (result, inserted) = exercise(&plan, |task, pos, old, dirty| {
        log.step(task, pos, old, dirty)
    })?;
    log.finish(result)?;
    let p = &plan.trials[0].probes[0];
    let mut row = Measurement {
        defaults: book.insertion_defaults(model, &inserted)?,
        ..Default::default()
    };
    if !scene {
        row.settings.insert(
            p.key.clone(),
            json!({"index":p.index,"unit":p.unit,"insertion_normalized":p.measured_start,
            "tested_display":p.tested_value(),"tested_normalized":p.target}),
        );
    }
    let sha = book.target_sha()?;
    book.add_observations(&sha, plan.source.device(), [(model, row)].into())?;
    if scene {
        book.record_scene_trial(&sha, plan.source.device(), model, p.index)?;
    } else {
        book.record_two_switch_reversal(model, p.index, &plan.approval);
    }
    Ok(())
}
