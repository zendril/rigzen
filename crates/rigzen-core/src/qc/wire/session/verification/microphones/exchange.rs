//! V18 and v21. Each cabinet has its own pair of selector defaults. Test only
//! those two literal keys on their own speaker, restoring each side
//! before changing the other. Never copy a menu between cabinets.
use super::*;
use crate::qc::Catalog;

impl VerificationPlan {
    pub fn mic_exchange(
        source: VacantGrid,
        spare: u8,
        ids: &[u32],
        isolation: Isolation,
    ) -> Result<Self> {
        Self::exchange_plan(source, spare, ids, isolation, None)
    }

    /// V21 requires two complete prior observations on this device and a
    /// new clean capture. No operator-provided keys are accepted.
    pub fn measured_mic_exchange(
        source: VacantGrid,
        spare: u8,
        id: u32,
        isolation: Isolation,
        book: &Catalog,
    ) -> Result<Self> {
        Self::exchange_plan(source, spare, &[id], isolation, Some(book))
    }

    fn exchange_plan(
        source: VacantGrid,
        spare: u8,
        ids: &[u32],
        isolation: Isolation,
        prior: Option<&Catalog>,
    ) -> Result<Self> {
        ensure!(
            (1..=16).contains(&ids.len()),
            "select 1 through 16 distinct QC factory cabinets"
        );
        let mut plan = Self::new(source, spare, ids, 0, false, isolation)?;
        let catalog = Catalog::from_target(plan.source.target_data().1)?;
        let mut proofs = None;
        if let Some(book) = prior {
            let [id] = ids else {
                anyhow::bail!("choose a single measured QC microphone pair")
            };
            book.check_trial_device(plan.source.device())?;
            ensure!(
                book.target_sha()? == catalog.target_sha()?,
                "QC measured microphone declarations differ"
            );
            let (menus, pins) = book.measured_mics(*id, plan.source.observed_us())?;
            plan.microphones = menus.clone();
            proofs = Some(pins);
        }
        let mut cabinets = vec![];
        for trial in &plan.trials {
            let menus = if proofs.is_some() {
                plan.microphones.clone()
            } else {
                catalog.exchange_mics(trial.id)?
            };
            let mut grid = rehearse::blank();
            let blank = grid.encode_to_vec();
            Step::Insert { model: trial.id }.packet(u64::MAX, &blank)?;
            let mut cabinet = rehearse::synthetic(trial);
            for menu in menus.values() {
                cabinet.params[menu.index]
                    .param_values
                    .fill(ParamValue::from_text(menu.default_key.clone()));
            }
            grid.chains[2].models[0] = cabinet;
            let insertion = grid.encode_to_vec();
            compare::inserted(&blank, &insertion, trial)?;
            ensure!(
                cycle(&menus, &insertion, |step, old, _| {
                    step.packet(u64::MAX, old)?;
                    Ok(())
                })? == 2,
                "expected an alternate for both QC microphone channels"
            );
            cabinets.push(json!({"model":trial.id,"name":trial.name,"channels":menus,
                "plugin_dependencies":catalog.spec(trial.id)?.plugins}));
        }
        let n = ids.len();
        let mut review = json!({
            "format":FORMAT,"version":18,"firmware":crate::firmware::COROS,
            "start":plan.source.report(false)?,"alternate":plan.spare,"isolation":plan.isolation,
            "catalog_sha256":plan.review()["catalog_sha256"],"cell":"R3C1","disconnected_row":true,
            "model_ids":ids,"cabinets":cabinets,"alternatives":2*n,
            "microphone_writes":4*n,"grid_requests":5*n,"selection_requests":n+n%2,
            "rehearsal":{"mode":"synthetic","device_access":false,"request_encodings":5*n},
            "saved_preset_writes":0,"port_writes":0,"audio_playback":false,"asset_selection":false,
            "method":"Check both defaults on each fresh cabinet. Select the other channel's declared microphone and restore the entire grid exactly, one side at a time. Clear each insertion on the other blank and return to the original clean start."
        });
        if let Some([bypass, cabinet]) = proofs {
            let declared = catalog.exchange_mics(ids[0])?;
            review["version"] = 21.into();
            review["measured_pair_only"] = true.into();
            review["shared_v9_plan"] = bypass.into();
            review["cabinet_v11_plan"] = cabinet.into();
            review["declared_defaults"] =
                json!({"1":declared[&1].default_key,"9":declared[&9].default_key});
            review["method"] = json!(
                "Check both selector starts against two matching insertions. Exchange only those measured keys on this speaker and reverse each change. Never select the differing declared default. Return to the exact clean start."
            );
        }
        plan.complete_trial(review)
    }
}

pub(super) fn exercise(
    plan: &VerificationPlan,
    mut execute: impl FnMut(Step<'_>, u8, &[u8], bool) -> Result<Vec<u8>>,
) -> Result<Value> {
    let catalog = Catalog::from_target(plan.source.target_data().1)?;
    let start = plan.source.position();
    let mut at = start;
    let mut grid = plan.source.working_grid().to_owned();
    let mut alternate = None;
    let mut tested = 0;
    for trial in &plan.trials {
        let menus = if plan.review()["version"] == 21 {
            ensure!(
                plan.trials.len() == 1
                    && plan.microphones.keys().copied().eq([1, 9])
                    && plan
                        .microphones
                        .values()
                        .all(|m| m.model == trial.id && m.exchange_only()),
                "invalid QC measured microphone trial"
            );
            plan.microphones.clone()
        } else {
            catalog.exchange_mics(trial.id)?
        };
        let insertion = execute(Step::Insert { model: trial.id }, at, &grid, false)?;
        compare::inserted(&grid, &insertion, trial)?;
        tested += cycle(&menus, &insertion, |step, old, expected| {
            ensure!(
                execute(step, at, old, true)? == expected,
                "QC microphone exchange readback differed on cabinet {}",
                trial.id
            );
            Ok(())
        })?;
        let position = if at == start { plan.spare } else { start };
        grid = execute(Step::Select { position }, at, &insertion, true)?;
        strict::blank(plan, position, &grid)?;
        if position == start {
            ensure!(
                grid == plan.source.working_grid(),
                "QC microphone trial start changed"
            );
        } else {
            ensure!(
                *alternate.get_or_insert_with(|| grid.clone()) == grid,
                "QC microphone alternate changed"
            );
        }
        at = position;
    }
    if at != start {
        grid = execute(Step::Select { position: start }, at, &grid, false)?;
    }
    let review = plan.review();
    ensure!(
        grid == plan.source.working_grid() && review["alternatives"] == tested,
        "incomplete QC microphone exchanges or failed clean return"
    );
    Ok(
        json!({"format":"rigzen.qc.microphone-verification.result","version":review["version"],
        "plan_id":plan.approval,"firmware":crate::firmware::COROS,
        "catalog_sha256":review["catalog_sha256"],"model_ids":review["model_ids"],
        "alternatives_verified":tested,"microphone_writes":2*tested,
        "grid_requests":review["grid_requests"],"selection_requests":review["selection_requests"],
        "defaults_restored":true,"clean_blank":true,"returned_to_start":true,"directory_unchanged":true,
        "saved_preset_writes":0,"port_writes":0,"audio_playback":false,"audio_verified":false}),
    )
}

pub(super) fn replay(
    catalog: &mut Catalog,
    source: VacantGrid,
    preview: &Value,
    journal: &[u8],
    read: impl FnMut(usize) -> Result<Vec<u8>>,
) -> Result<()> {
    let measured = preview["version"] == 21;
    let plan = VerificationPlan::exchange_plan(
        source,
        serde_json::from_value(preview["alternate"].clone())?,
        &serde_json::from_value::<Vec<u32>>(preview["model_ids"].clone())?,
        serde_json::from_value(preview["isolation"].clone())?,
        measured.then_some(&*catalog),
    )?;
    let digest = catalog.target_sha()?;
    ensure!(
        plan.review()["catalog_sha256"] == digest,
        "QC microphone exchange uses different declarations"
    );
    let mut log = strict::Replay::new(&plan, preview, journal, read)?;
    let result = exercise(&plan, |task, pos, old, dirty| {
        log.step(task, pos, old, dirty)
    })?;
    log.finish(result)?;
    if measured {
        return catalog.record_measured_mics(
            plan.trials[0].id,
            plan.source.device(),
            plan.source.observed_us(),
            plan.microphones,
        );
    }
    let batch = plan
        .trials
        .iter()
        .map(|t| catalog.exchange_mics(t.id))
        .collect::<Result<Vec<_>>>()?;
    catalog.add_verified_mic_batch(&digest, plan.source.device(), batch)
}
