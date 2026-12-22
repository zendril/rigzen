use super::*;
use crate::digest;
use crate::qc::{
    source::{
        install::test_insertion,
        repository::{Repository, Trial},
    },
    sweep::Outputs,
    wire::GRID,
};

type Journal<'a> = dyn FnMut(Value, Option<&[u8]>) -> Result<()> + 'a;

struct Run<'a, 'b, T> {
    session: &'a mut Session<'b, T>,
    serial: &'a str,
    plan: &'a VerificationPlan,
    raw: Vec<u8>,
    outputs: Outputs,
    pointer: Position,
    journal: &'a mut Journal<'a>,
}

impl<T: Transport> Run<'_, '_, T> {
    fn guard(&mut self, current: &[u8], dirty: bool, directory: bool) -> Result<()> {
        let s = &mut self.session;
        ensure!(
            s.identity()? == self.serial && s.outputs()? == self.outputs,
            "QC identity or output state changed"
        );
        if directory {
            ensure!(
                s.directory(&self.pointer.folder)? == self.plan.source.target_data().0,
                "QC setlist changed"
            );
        }
        let observed: Grid = s.request(PRESET)?;
        ensure!(
            observed.preset == current,
            "working grid drift before operation"
        );
        s.confirm_selection(&(self.pointer.clone(), 0, dirty))
    }

    fn change_blank(&mut self, grid: &[u8], dirty: bool) -> Result<VacantGrid> {
        let from = self.pointer.index.context("missing QC position")?;
        let to = if from == u32::from(self.plan.spare) {
            self.plan.source.position()
        } else {
            self.plan.spare
        };
        directory::vacant(self.plan.source.target_data().0, to)?;
        (self.journal)(
            json!({"intent":"select_verified_blank","position":to,"dirty":dirty,"from_sha256":digest(grid)}),
            None,
        )?;
        self.guard(grid, dirty, true)
            .context("QC blank preflight failed before sending the position request")?;
        self.session
            .change_position(&self.pointer.folder, from, 0, dirty, u32::from(to))
            .context(
                "QC blank selection unconfirmed. Inspect the current position without resending",
            )?;
        self.pointer.index = Some(to.into());
        self.session
            .confirm_selection(&(self.pointer.clone(), 0, false))
            .context("could not confirm the selected QC blank and clean state")?;
        let next = self
            .session
            .vacant(self.serial, now_us()?, to, self.raw.clone())
            .context("could not read the newly selected QC blank")?;
        ensure!(
            next.target_data().0 == self.plan.source.target_data().0,
            "QC directory drift after recall"
        );
        plan::require_blank(&next)?;
        self.guard(next.working_grid(), false, false)
            .context("final check of the selected QC blank failed")?;
        (self.journal)(
            json!({"observed":"clean_blank","position":to,"sha256":digest(next.working_grid())}),
            (self.plan.records_scalar_grids() || self.plan.needs_complete_journal())
                .then_some(next.working_grid()),
        )?;
        Ok(next)
    }

    // Send exactly once. Poll only the old buffer for a bounded transition.
    // Every other discrepancy is terminal, including during restoration.
    fn update(
        &mut self,
        old: &[u8],
        dirty: bool,
        encode: impl FnOnce(u64) -> Result<Vec<u8>>,
    ) -> Result<Vec<u8>> {
        self.guard(old, dirty, !dirty)?;
        self.session.id += 1;
        let body = encode(self.session.id)?;
        self.once(old, dirty, GRID, &body)
    }

    fn once(&mut self, old: &[u8], dirty: bool, command: u16, body: &[u8]) -> Result<Vec<u8>> {
        self.session.send(command, body)?;
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            std::thread::sleep(Duration::from_millis(if dirty { 25 } else { 90 }));
            let (p, scene, changed) = self.session.selection()?;
            ensure!(
                p == self.pointer && scene == 0 && (!dirty || changed),
                "unexpected working selection or dirty flag"
            );
            let after: Grid = self.session.request(PRESET)?;
            if after.preset == old {
                ensure!(
                    Instant::now() < until,
                    "no observed change after one request, delivery uncertain"
                );
                continue;
            }
            self.guard(&after.preset, true, self.plan.needs_complete_journal())?;
            return Ok(after.preset);
        }
    }

    fn trial_step(
        &mut self,
        task: impl strict::Action,
        position: u8,
        grid: &[u8],
        dirty: bool,
    ) -> Result<Vec<u8>> {
        ensure!(
            self.pointer.index == Some(position.into()),
            "QC trial position changed"
        );
        if let Some(to) = task.selection() {
            let start = self.plan.source.position();
            ensure!(
                (position == start && to == self.plan.spare)
                    || (position == self.plan.spare && to == start),
                "QC trial must stay on the two reviewed blanks"
            );
            let blank = self.change_blank(grid, dirty)?;
            ensure!(blank.position() == to, "unexpected QC trial selection");
            return Ok(blank.working_grid().to_vec());
        }
        (self.journal)(task.intent(position, grid, dirty), None)?;
        self.guard(grid, dirty, true)?;
        self.session.id += 1;
        let id = self.session.id;
        let packet = task.packet(id, grid)?;
        let after = self.once(grid, dirty, packet.0, &packet.1)?;
        (self.journal)(task.receipt(position, id, &packet, &after), Some(&after))?;
        Ok(after)
    }

    fn scalar(
        &mut self,
        old: &[u8],
        column: u8,
        index: usize,
        value: f32,
        expected: &[u8],
        intent: Value,
    ) -> Result<Vec<u8>> {
        ensure!(old != expected, "redundant parameter verification");
        (self.journal)(intent, None)?;
        let after = self.update(old, true, |id| {
            ensure!(
                rehearse_scalar(id, 2, column, index, value)?.to_bits() == value.to_bits(),
                "scalar rehearsal failed"
            );
            Ok(update_scalar(id, 2, column.into(), index.try_into()?, value).encode_to_vec())
        })?;
        if after != expected {
            (self.journal)(
                json!({"observed":"wrong_scalar_readback","index":index}),
                Some(&after),
            )?;
            anyhow::bail!("wrong QC scalar value, scene or address at index {index}");
        }
        Ok(after)
    }

    fn bypass(
        &mut self,
        old: &[u8],
        column: u8,
        model: u32,
        value: bool,
        expected: &[u8],
        intent: Value,
    ) -> Result<()> {
        ensure!(old != expected, "redundant QC bypass verification");
        (self.journal)(intent, None)?;
        let after = self.update(old, true, |id| {
            crate::qc::source::install::isolated_bypass(id, column, model, value)
        })?;
        if after != expected {
            (self.journal)(
                json!({"observed":"wrong_bypass_readback","model":model}),
                Some(&after),
            )?;
            anyhow::bail!("unexpected shared QC bypass readback");
        }
        if matches!(self.plan.review()["version"].as_u64(), Some(9 | 12))
            && self.plan.review()["format"] == "rigzen.qc.verification"
        {
            (self.journal)(
                json!({"observed":"shared_bypass","model":model,"sha256":digest(&after)}),
                Some(&after),
            )?;
        }
        Ok(())
    }

    fn tone(
        &mut self,
        blank: &VacantGrid,
        revisions: &[plan::Revision],
    ) -> Result<(Vec<u8>, Value)> {
        let mut grid = blank.working_grid().to_vec();
        for (i, (&col, t)) in revisions[0].blocks.iter().enumerate() {
            (self.journal)(
                json!({"intent":"tone_insert","column":col,"model":t.id,
                "before":digest(&grid)}),
                None,
            )?;
            let after = self.update(&grid, i != 0, |id| {
                crate::qc::source::install::isolated_insertion(id, col, t.id)
            })?;
            (self.journal)(
                json!({"observed":"tone_insertion","column":col,"model":t.id,
                "sha256":digest(&after)}),
                Some(&after),
            )?;
            compare::inserted_at(&grid, &after, t, col.into())?;
            grid = after;
        }
        let (grid, result) = tone::exercise(&grid, revisions, |old, col, change, next, intent| {
            let index = match change {
                tone::Change::File(seq, field) => {
                    (self.journal)(intent, None)?;
                    let after = self.update(old, true, |id| {
                        ensure!(id >= 16384, "unexpected QC read counter");
                        crate::qc::source::install::isolated_asset(seq, col, &field)
                    })?;
                    (self.journal)(
                        json!({"observed":"file_readback","column":col,"model":field.model,"index":field.index,
                        "sha256":digest(&after)}),
                        Some(&after),
                    )?;
                    ensure!(
                        after == next,
                        "QC file selector differed from the expected grid at index {}",
                        field.index
                    );
                    Some(field.index)
                }
                tone::Change::Scalar(index, value) => {
                    self.scalar(old, col, index, value, next, intent)?;
                    Some(index)
                }
                tone::Change::Bypass(model, value) => {
                    self.bypass(old, col, model, value, next, intent)?;
                    None
                }
            };
            (self.journal)(
                json!({"observed":"tone_readback","column":col,"index":index,
                "sha256":digest(next)}),
                None,
            )
        })?;
        self.guard(&grid, true, true)?;
        Ok((grid, result))
    }

    fn model(&mut self, blank: &VacantGrid, t: &Trial) -> Result<(Vec<u8>, Value)> {
        let old = blank.working_grid();
        (self.journal)(
            json!({"intent":"insert","model":t.id,"position":blank.position(),"before":digest(old)}),
            None,
        )?;
        let grid = self.update(old, false, |id| test_insertion(id, t.id))?;
        (self.journal)(
            json!({"observed":"insertion_readback","model":t.id,"sha256":digest(&grid)}),
            Some(&grid),
        )?;
        compare::inserted(old, &grid, t)?;
        let mut verified = vec![];
        let mut skipped = vec![];
        let mut passed = std::collections::BTreeSet::new();
        let mut gated_controls = 0u64;
        let mut activations = 0u64;
        for (ordinal, probe) in t.probes.iter().enumerate() {
            let index = probe.index;
            if self.plan.records_scalar_grids() {
                use plan::gated::{Exercise, exercise};
                match exercise(t, ordinal, &grid, &passed)? {
                    Exercise::Skip(reason) => {
                        (self.journal)(reason.clone(), None)?;
                        skipped.push(reason);
                    }
                    Exercise::Test {
                        initial,
                        writes,
                        receipt,
                    } => {
                        let mut previous = grid.as_slice();
                        for w in &writes {
                            let observed = self.scalar(
                                previous,
                                0,
                                w.index,
                                w.target,
                                &w.expected,
                                w.intent.clone(),
                            )?;
                            (self.journal)(w.readback.clone(), Some(&observed))?;
                            previous = &w.expected;
                        }
                        (self.journal)(receipt, None)?;
                        passed.insert(index);
                        gated_controls += u64::from(probe.gate.is_some());
                        activations += u64::from(writes.len() == 4);
                        verified.push(json!({"probe":probe,"insertion_bits":initial.to_bits()}));
                    }
                }
                continue;
            }
            let Ok((from, expected)) = compare::scalar(&grid, t.id, index, probe.target) else {
                let reason = json!({"skipped":"unsupported_native_field","model":t.id,"index":index,"key":probe.key});
                (self.journal)(reason.clone(), None)?;
                skipped.push(reason);
                continue;
            };
            // Differences here concern declaration accuracy only. Edits
            // and reversals below require exact bits throughout the grid.
            if !probe.matches_insertion(from) || from == probe.target {
                let reason = json!({"skipped":"default_mismatch","model":t.id,"index":index,
                    "key":probe.key,"expected":probe.expected,"read":from});
                (self.journal)(reason.clone(), None)?;
                skipped.push(reason);
                continue;
            }
            let (_, restored) = compare::scalar(&expected, t.id, index, from)?;
            ensure!(restored == grid, "non-reversible QC projection");
            self.scalar(
                &grid,
                0,
                index,
                probe.target,
                &expected,
                json!({"intent":"probe","model":t.id,"probe":probe,"from_bits":from.to_bits()}),
            )?;
            let restore = json!({"intent":"restore","model":t.id,"index":index,
                "observed_sha256":digest(&expected)});
            self.scalar(&expected, 0, index, from, &grid, restore)?;
            verified.push(json!({"probe":probe,"insertion_bits":from.to_bits()}));
            (self.journal)(
                json!({"verified":"shared_scalar","model":t.id,"probe":probe,
                "insertion_bits":from.to_bits(),"restored_sha256":digest(&grid)}),
                None,
            )?;
        }
        if t.bypass_test {
            let (from, edited) = compare::bypass(&grid, 0, t.id)?;
            ensure!(
                self.plan.review()["version"] != 9 || !from,
                "QC model {} inserted bypassed, stopping before the shared bypass test",
                t.id
            );
            ensure!(
                self.plan.review()["version"] != 12 || from,
                "QC model {} inserted active, stopping before the approved bypassed-insertion trial",
                t.id
            );
            let (to, reversed) = compare::bypass(&edited, 0, t.id)?;
            ensure!(
                from != to && reversed == grid,
                "unverified QC bypass projection"
            );
            for (old, value, next) in [(&grid, to, &edited), (&edited, from, &grid)] {
                let intent =
                    json!({"intent":"bypass","model":t.id,"value":value,"before":digest(old)});
                self.bypass(old, 0, t.id, value, next, intent)?;
            }
            (self.journal)(
                json!({"verified":"shared_bypass","model":t.id,"initial":from,"restored_sha256":digest(&grid)}),
                None,
            )?;
        }
        (self.journal)(
            json!({"verified":"model","model":t.id,"tested":verified.len(),
            "plugin_dependency":t.plugin,"license_confirmed":false}),
            None,
        )?;
        let mut result = json!({"id":t.id,"name":t.name,"plugin_dependency":t.plugin,
            "insertion_sha256":digest(&grid),"verified_shared_controls":verified,"skipped":skipped,
            "verified_shared_bypass":t.bypass_test});
        if self.plan.review()["version"] == 6 {
            result["gated_controls_verified"] = gated_controls.into();
            result["gate_activations"] = activations.into();
        }
        Ok((grid, result))
    }
}

pub fn verify_models<T: Transport>(
    transport: &mut T,
    permit: VerificationPermit,
    mut journal: impl FnMut(Value, Option<&[u8]>) -> Result<()>,
) -> Result<Value> {
    let plan = permit.0;
    connected(transport, |session, serial, start| {
        let raw = session.catalog(serial)?;
        let before = session.vacant(serial, start, plan.source.position(), raw.clone())?;
        ensure!(
            before.device() == plan.source.device()
                && before.scene() == 'A'
                && before.dirty() == plan.source.dirty()
                && before.target_data().0 == plan.source.target_data().0
                && before.working_grid() == plan.source.working_grid(),
            "starting QC state differs from the exact private backup"
        );
        ensure!(
            Repository::read(&raw)
                .compare(&Repository::read(plan.source.target_data().1))
                .compatible
                && crate::qc::Catalog::from_target(&raw)?.draft_sha()
                    == plan.review()["catalog_sha256"],
            "QC catalog changed after verification preview"
        );
        if let Some(expected) = plan.review().get("library_sha256") {
            let library = session.checked_library(
                serial,
                plan.review()["catalog_sha256"]
                    .as_str()
                    .context("missing QC declaration hash")?,
            )?;
            ensure!(
                expected == &library.sha256,
                "QC library changed after preview"
            );
        }
        let outputs = session.outputs()?;
        outputs.guard(plan.isolation)?;
        let pointer = session.selection()?.0;
        ensure!(
            pointer.index == Some(before.position().into()),
            "QC position changed"
        );
        let mut observed = json!({"observed":"before","output_state":outputs,"sha256":digest(before.working_grid())});
        if plan.records_scalar_grids() || plan.needs_complete_journal() {
            observed["plan_id"] = json!(plan.approval);
        }
        journal(observed, Some(before.working_grid()))?;
        let mut run = Run {
            session,
            serial,
            plan: &plan,
            raw,
            outputs,
            pointer,
            journal: &mut journal,
        };
        let mut blank = if before.dirty() {
            run.change_blank(before.working_grid(), true)?
        } else {
            before
        };
        plan::require_blank(&blank)?;
        if plan.needs_complete_journal() {
            let result = if plan.review()["format"] == plan::coupled::FORMAT {
                plan::coupled::exercise(&plan, |task, position, grid, dirty| {
                    run.trial_step(task, position, grid, dirty)
                })?
            } else if plan.review()["format"] == plan::looper::FORMAT {
                plan::looper::exercise(&plan, |task, position, grid, dirty| {
                    run.trial_step(task, position, grid, dirty)
                })?
                .0
            } else if plan.review()["format"] == scene_control::FORMAT
                || plan.review()["format"] == scene_control::TWO_SWITCH
            {
                scene_control::exercise(&plan, |task, position, grid, dirty| {
                    run.trial_step(task, position, grid, dirty)
                })?
            } else if plan.structure.is_some() {
                structure::exercise(&plan, |task, position, grid, dirty| {
                    run.trial_step(task, position, grid, dirty)
                })?
            } else {
                microphones::exercise(&plan, |task, position, grid, dirty| {
                    run.trial_step(task, position, grid, dirty)
                })?
            };
            run.guard(plan.source.working_grid(), false, true)?;
            (run.journal)(result.clone(), None)?;
            return Ok(result);
        }
        if plan.trials.is_empty() {
            ensure!(
                plan.source.dirty() && blank.position() == plan.spare,
                "did not clear the test grid"
            );
            run.guard(blank.working_grid(), false, true)?;
            let result = json!({"format":"rigzen.qc.clear-test.result","plan_id":plan.approval,"clean_blank":true,
                "position":blank.position(),"directory_unchanged":true,"saved_preset_writes":0,"original_unsaved_discarded":true,
                "models_inserted":0,"audio_playback":false});
            (run.journal)(result.clone(), None)?;
            return Ok(result);
        }
        let mut total = 0;
        let mut editable = 0;
        let mut models = Vec::new();
        let mut tone_result = None;
        if !plan.revisions.is_empty() {
            let (grid, outcome) = run.tone(&blank, &plan.revisions)?;
            tone_result = Some(outcome);
            blank = run.change_blank(&grid, true)?;
        } else {
            for trial in &plan.trials {
                let (grid, result) = run
                    .model(&blank, trial)
                    .with_context(|| format!("QC model {} verification stopped", trial.id))?;
                let n = result["verified_shared_controls"]
                    .as_array()
                    .context("missing verification records")?
                    .len();
                total += n;
                editable += usize::from(n > 0);
                models.push(result);
                blank = run.change_blank(&grid, true)?;
            }
        }
        if blank.position() != plan.source.position() {
            blank = run.change_blank(blank.working_grid(), false)?;
        }
        run.guard(blank.working_grid(), false, true)?;
        if !plan.source.dirty() {
            ensure!(
                blank.working_grid() == plan.source.working_grid(),
                "starting clean grid did not return exactly"
            );
        }
        let mut result = json!({"format":"rigzen.qc.verification.result","plan_id":plan.approval,
            "shared_bypass_verified":plan.trials.iter().filter(|t|t.bypass_test).count(),
            "version":plan.review()["version"],"firmware":crate::firmware::COROS,"catalog_sha256":plan.review()["catalog_sha256"],
            "models":models,
            "models_inserted":plan.trials.len(),"models_adjusted":editable,"shared_parameters_verified":total,
            "returned_to_start":true,"clean_blank":true,"directory_unchanged":true,
            "saved_preset_writes":0,"original_unsaved_discarded":plan.source.dirty(),
            "licenses_confirmed":false,"audio_playback":false});
        if plan.review()["version"] == 6 {
            for key in ["gated_controls_verified", "gate_activations"] {
                result[key] = models
                    .iter()
                    .filter_map(|m| m[key].as_u64())
                    .sum::<u64>()
                    .into();
            }
        }
        if let Some(tone) = tone_result {
            result["format"] = "rigzen.qc.tone-verification.result".into();
            result["models_inserted"] = plan.revisions[0].blocks.len().into();
            for key in [
                "models",
                "models_adjusted",
                "shared_parameters_verified",
                "shared_bypass_verified",
            ] {
                result
                    .as_object_mut()
                    .context("missing tone results")?
                    .remove(key);
            }
            result["tone"] = tone;
        }
        (run.journal)(result.clone(), None)?;
        Ok(result)
    })
}
