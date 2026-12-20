//! One menu, one isolated insertion and one complete packet journal.
//! Nothing is accepted from a prefix, even after a successful reversal.
use super::{strict::Action, *};
use crate::qc::{
    Catalog,
    source::{
        install::{catalog_scalar, test_insertion},
        repository::Measurement,
    },
    wire::GRID,
};

pub const FORMAT: &str = "rigzen.qc.looper-menu";
const MODEL: u32 = 27000;

#[derive(Clone, Copy, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Step {
    Insert,
    Change { index: usize, bits: u32 },
    Restore { index: usize, bits: u32 },
    Select { position: u8 },
}

impl Action for Step {
    const INTENT: &'static str = "looper_menu_trial";
    const OBSERVATION: &'static str = "looper_menu_readback";

    fn selection(self) -> Option<u8> {
        match self {
            Self::Select { position } => Some(position),
            _ => None,
        }
    }

    fn packet(self, id: u64, _grid: &[u8]) -> Result<(u16, Vec<u8>)> {
        Ok((
            GRID,
            match self {
                Self::Insert => test_insertion(id, MODEL)?,
                Self::Change { index, bits } | Self::Restore { index, bits } => {
                    ensure!(
                        matches!(index,13..=16 | 18 | 20..=22),
                        "protected Looper X address"
                    );
                    catalog_scalar(id, 2, 0, index, f32::from_bits(bits))?
                }
                Self::Select { .. } => anyhow::bail!("unexpected Looper X selection packet"),
            },
        ))
    }
}

impl VerificationPlan {
    /// Separately approve exactly one shared menu. Never include any
    /// action, clock, route, level, bypass, scene or recording operation.
    pub fn looper_menu(
        source: VacantGrid,
        spare: u8,
        model: u32,
        key: &str,
        isolation: Isolation,
    ) -> Result<Self> {
        ensure!(model == MODEL, "--looper-menu requires --id 27000");
        let mut plan = Self::new(source, spare, &[MODEL], 0, false, isolation)?;
        let catalog = Catalog::from_target(plan.source.target_data().1)?;
        let mut trial = catalog.looper_trial()?;
        trial.probes.retain(|p| p.key == key);
        let choices = trial.looper_choices()?;
        let p = &trial.probes[0];

        let mut grid = rehearse::blank();
        let blank = grid.encode_to_vec();
        Step::Insert.packet(u64::MAX, &blank)?;
        grid.chains[2].models[0] = rehearse::synthetic(&trial);
        let mask = &mut grid.bypass[2].columns[0];
        mask.scene_mode = Some(false);
        mask.scenes = vec![crate::qc::preset::Flag { bypass: false }; 8];
        let insertion = grid.encode_to_vec();
        compare::inserted(&blank, &insertion, &trial)?;
        cycle(&trial, &insertion, |task, old, _| {
            task.packet(u64::MAX, old)?;
            Ok(())
        })?;
        let writes = 2 * (choices.len() - 1);
        let review = json!({"format":FORMAT,"version":1,"firmware":crate::firmware::COROS,
            "start":plan.source.report(false)?,"alternate":plan.spare,"isolation":plan.isolation,
            "catalog_sha256":catalog.draft_sha(),"model":MODEL,"name":trial.name,"key":key,"index":p.index,
            "initial_bits":p.expected.to_bits(),
            "choices":choices.iter().map(|(label,raw)| json!({"label":label,"bits":raw.to_bits()})).collect::<Vec<_>>(),
            "cell":"R3C1","disconnected_row":true,"scope":"shared",
            "max_parameter_writes":writes,"grid_requests":writes + 1,"selection_requests":2,
            "saved_preset_writes":0,"port_writes":0,"max_bypass_writes":0,"audio_playback":false,
            "looper_transport":false,"recording":false,"clock_start":false,"routing":false,
            "method":"Insert Looper X on a disconnected row. Change only this menu, restoring the entire insertion after each alternative. Require a verified alternate blank and exact return to the starting blank."});
        plan.trials = vec![trial];
        plan.complete_trial(review)
    }
}

fn cycle(
    trial: &Trial,
    insertion: &[u8],
    mut check: impl FnMut(Step, &[u8], &[u8]) -> Result<()>,
) -> Result<()> {
    let choices = trial.looper_choices()?;
    trial.check_looper(insertion, 2, 0, true)?;
    let p = &trial.probes[0];
    let index = p.index;
    for (_, target) in choices {
        if target.to_bits() == p.expected.to_bits() {
            continue;
        }
        let (initial, edited) = compare::scalar(insertion, MODEL, index, target)?;
        let (to, restored) = compare::scalar(&edited, MODEL, index, initial)?;
        ensure!(
            p.matches_insertion(initial)
                && insertion != edited
                && to.to_bits() == target.to_bits()
                && restored == insertion,
            "unexpected Looper X menu value or reversal"
        );
        check(
            Step::Change {
                index,
                bits: target.to_bits(),
            },
            insertion,
            &edited,
        )?;
        check(
            Step::Restore {
                index,
                bits: initial.to_bits(),
            },
            &edited,
            insertion,
        )?;
    }
    Ok(())
}

pub fn exercise(
    plan: &VerificationPlan,
    mut execute: impl FnMut(Step, u8, &[u8], bool) -> Result<Vec<u8>>,
) -> Result<(Value, Vec<u8>)> {
    let start = plan.source.position();
    let before = plan.source.working_grid();
    let trial = &plan.trials[0];
    let inserted = execute(Step::Insert, start, before, false)?;
    compare::inserted(before, &inserted, trial)?;
    cycle(trial, &inserted, |step, old, expected| {
        ensure!(
            execute(step, start, old, true)? == expected,
            "Looper X menu change or reversal differed from the full expected grid"
        );
        Ok(())
    })?;
    let alternate = execute(
        Step::Select {
            position: plan.spare,
        },
        start,
        &inserted,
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
        "Looper X trial did not return to the exact starting blank"
    );
    let p = &trial.probes[0];
    Ok((
        json!({"format":"rigzen.qc.looper-menu.result","version":1,"plan_id":plan.approval,
        "model":MODEL, "key":p.key,"index":p.index,"initial_bits":p.expected.to_bits(),
        "changes_and_restorations":trial.looper_choices()?.len()-1,
        "clean_blank":true,"returned_to_start":true,"directory_unchanged":true,
        "saved_preset_writes":0,"looper_transport":false,"audio_playback":false}),
        inserted,
    ))
}

pub fn replay(
    catalog: &mut Catalog,
    source: VacantGrid,
    preview: &Value,
    journal: &[u8],
    read: impl FnMut(usize) -> Result<Vec<u8>>,
) -> Result<()> {
    let plan = VerificationPlan::looper_menu(
        source,
        serde_json::from_value(preview["alternate"].clone())?,
        serde_json::from_value(preview["model"].clone())?,
        preview["key"].as_str().context("missing Looper X key")?,
        serde_json::from_value(preview["isolation"].clone())?,
    )?;
    let digest = catalog.target_sha()?;
    ensure!(
        plan.review()["catalog_sha256"] == digest,
        "QC Looper X declarations differ"
    );
    let mut log = strict::Replay::new(&plan, preview, journal, read)?;
    let (result, grid) = exercise(&plan, |step, pos, old, dirty| {
        log.step(step, pos, old, dirty)
    })?;
    log.finish(result)?;
    let trial = &plan.trials[0];
    let p = &trial.probes[0];
    let receipt = json!({"index":p.index,"unit":p.unit,"insertion_normalized":p.expected,
        "tested_display":p.tested_value(),"tested_normalized":p.target,
        "verified_menu":trial.looper_choices()?.into_iter().map(|(label,_)|label).collect::<Vec<_>>()});
    let observation = Measurement {
        bypass: false,
        defaults: catalog.insertion_defaults(MODEL, &grid)?,
        settings: [(p.key.clone(), receipt)].into(),
    };
    catalog.add_observations(&digest, plan.source.device(), [(MODEL, observation)].into())
}
