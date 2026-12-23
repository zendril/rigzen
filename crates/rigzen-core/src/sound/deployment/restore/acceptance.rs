//! Repeatable acceptance exercises on independently bound in-memory receivers.
//! Only source definitions and declared prerequisites enter the simulation.
use super::*;
use memory::Memory;
use run::{Issue, Outcome, Pause};

/// Always exercise the entire declared rig. No stored journal, prior report,
/// audio result or simulated identity can authorize a real operation.
pub fn acceptance(
    bytes: &[u8],
    review: &recovery::Review<'_>,
    audio: Option<&crate::audio::Comparison>,
    read: impl FnMut(&str) -> Result<Vec<u8>>,
) -> Result<Value> {
    let (job, preflight, plan) = Job::assess(bytes, review, read)?;
    let coverage = coverage::Report::new(&job.layout, &job.members, &job.scope, &plan.review)?
        .plan(&Inventory::simulated_empty(), &plan.positions)?;
    let scenarios = preflight.ready().then(|| job.scenarios()).transpose()?;
    Ok(json!({
        "format":"rigzen.recovery-acceptance","version":1,"scope":job.scope,
        "status":if scenarios.is_some() {"simulation_passed"} else {"blocked"},
        "preflight":preflight,"configuration_coverage":coverage,
        "simulation_complete":scenarios.is_some(),"scenarios":scenarios,
        "musical_checks":musical_checks(audio),
        "offline_only":true,"device_access":false,"device_writes":0,
        "device_write_allowed":false,"execution_allowed":false,"automatic_retry":false,
        "full_device_restore_complete":false,"hardware_ready":false,
        "physical_restore_verified":false,"recall_verified":false,
        "audio_verified":false,"listening_verified":false
    }))
}

#[derive(Serialize)]
struct Replacement {
    simulated_saves: usize,
    preserved_sounds: usize,
    repeat_configuration_writes: usize,
    observations_sha256: String,
    journal_head: String,
}

impl Job {
    fn scenarios(&self) -> Result<Value> {
        let mut clean = Memory::default();
        let all = self.replacement(&mut clean, self.members.len())?;
        let mut replacements = BTreeMap::new();
        for (lost, other) in [(Area::Qc, Area::H90), (Area::H90, Area::Qc)] {
            let count = self.members.iter().filter(|m| m.area() == lost).count();
            if count == 0 {
                continue;
            }
            let mut store = clean.clone();
            store.replace(lost);
            store.replace(Area::Journal);
            let result = self.replacement(&mut store, count)?;
            ensure!(
                store.data.get(&other) == clean.data.get(&other)
                    && store.binding(other)? == clean.binding(other)?,
                "replacement changed the surviving receiver"
            );
            replacements.insert(lost, result);
        }
        Ok(json!({
            "empty_rig":all,"replace":replacements,
            "interruptions":self.interruptions()?
        }))
    }

    // Audit the durable record first. Discard the journal before applying
    // again so a stale completion marker cannot explain a zero-write repeat.
    fn replacement(&self, store: &mut Memory, expected: usize) -> Result<Replacement> {
        let before = store.writes;
        let first = self.evaluate(store, Mode::Start, None)?;
        ensure!(
            first.complete() && first.published == expected && store.writes == before + expected,
            "replacement did not create exactly the missing sounds"
        );
        self.audit(store, &first)?;
        store.replace(Area::Journal);
        let repeat = self.evaluate(store, Mode::Start, None)?;
        ensure!(
            repeat.complete()
                && repeat.published == 0
                && store.writes == before + expected
                && repeat.observations == first.observations,
            "fresh reapplication changed a simulated destination"
        );
        Ok(Replacement {
            simulated_saves: first.published,
            preserved_sounds: self.members.len() - expected,
            repeat_configuration_writes: repeat.published,
            observations_sha256: first.observations,
            journal_head: first.log.head().to_owned(),
        })
    }

    fn audit(&self, store: &mut Memory, previous: &Outcome) -> Result<()> {
        let replay = self.evaluate(store, Mode::Audit, None)?;
        ensure!(
            replay.published == 0
                && replay.log.head() == previous.log.head()
                && replay.observations == previous.observations
                && replay.issues == previous.issues
                && replay.log.progress() == previous.log.progress(),
            "audit did not reproduce simulated recovery"
        );
        Ok(())
    }

    fn interruptions(&self) -> Result<Value> {
        let mut grid = BTreeMap::new();
        let mut deliveries = BTreeMap::new();
        for member in &self.members {
            if let Some(qc) = &member.qc {
                grid.insert(member.key(), qc::source::install::interruptions(qc)?);
            }
            // All positions share the journal protocol. Exercise one lost
            // response and one absent result per distinct delivery adapter.
            if let std::collections::btree_map::Entry::Vacant(entry) =
                deliveries.entry(member.area())
            {
                entry.insert(self.save_interruptions(member.key())?);
            }
        }
        Ok(json!({
            "qc_construction":grid,"publication":deliveries,
            "recall":self.interrupt_read(Pause::Recall)?,
            "final_verification":self.interrupt_read(Pause::Verification)?
        }))
    }

    fn save_interruptions(&self, key: &str) -> Result<Value> {
        let id = plan::step(key);
        let interrupt = |after| -> Result<(Memory, Outcome)> {
            let mut store = Memory::default();
            let paused = self.evaluate(
                &mut store,
                Mode::Start,
                Some(Pause::Save(Stop { key, after })),
            )?;
            ensure!(
                paused.log.progress().phase == Phase::IntentRecorded
                    && paused
                        .graph
                        .steps
                        .get(paused.log.progress().completed.len())
                        .is_some_and(|s| s.id == id),
                "simulated publication missed the interruption"
            );
            self.audit(&mut store, &paused)?;
            Ok((store, paused))
        };

        let (mut absent, pending) = interrupt(Boundary::Intent)?;
        let held = self.evaluate(&mut absent, Mode::Resume, None)?;
        ensure!(
            !held.complete()
                && held.issues.len() == 1
                && held.issues.get(&id) == Some(&Issue::DeliveryUncertain)
                && held.log.head() == pending.log.head()
                && held.published == 0
                && absent.writes == pending.published,
            "uncertain publication was retried or marked complete"
        );

        let (mut saved, paused) = interrupt(Boundary::AfterSave)?;
        ensure!(
            paused.issues.is_empty() && saved.writes == absent.writes + 1,
            "simulated lost acknowledgement did not leave one saved result"
        );
        let done = self.evaluate(&mut saved, Mode::Resume, None)?;
        ensure!(
            done.complete()
                && done.log.progress().reconciled.contains(&id)
                && paused.published + done.published == self.members.len()
                && saved.writes == self.members.len(),
            "lost acknowledgement did not reconcile exactly once"
        );
        let repeat = self.evaluate(&mut saved, Mode::Resume, None)?;
        ensure!(
            repeat.complete()
                && repeat.log.head() == done.log.head()
                && repeat.published == 0
                && saved.writes == self.members.len(),
            "completed journal repeated a publication"
        );
        Ok(json!({"key":key,"absent_after_intent":held.issues[&id],
            "uncertain_retries":held.published,"lost_acknowledgement":"reconciled",
            "simulated_saves":saved.writes,"repeat_configuration_writes":repeat.published}))
    }

    fn interrupt_read(&self, pause: Pause<'_>) -> Result<Value> {
        let mut store = Memory::default();
        let paused = self.evaluate(&mut store, Mode::Start, Some(pause))?;
        let progress = paused.log.progress();
        let step = paused
            .graph
            .steps
            .get(progress.completed.len())
            .context("missing read interruption")?;
        ensure!(
            progress.phase == Phase::PreflightVerified
                && paused.issues.is_empty()
                && paused.published == self.members.len(),
            "missed the verification interruption"
        );
        self.audit(&mut store, &paused)?;
        let done = self.evaluate(&mut store, Mode::Resume, None)?;
        ensure!(
            done.complete()
                && done.observations == paused.observations
                && done.published == 0
                && store.writes == self.members.len(),
            "readback recovery changed a saved sound"
        );
        Ok(json!({"step":step.id,"reverified":true,"resume_configuration_writes":done.published}))
    }
}

fn musical_checks(audio: Option<&crate::audio::Comparison>) -> Value {
    let measurements = audio.map(|c| {
        let levels = c.passes.iter().map(|pass| json!({
            "label":pass.label,"return_sha256":pass.return_sha256,
            "headroom_to_ceiling_db":pass.levels.true_peak_dbtp.map(|peak| c.ceiling_dbtp-peak),
        })).collect::<Vec<_>>();
        json!({"comparison":c.summary(),"ceiling_dbtp":c.ceiling_dbtp,"headroom":levels,
            "reference_sha256":c.signal.reference_sha256,"send_sha256":c.signal.send_wav_sha256})
    });
    json!({"measurements":measurements,"linked_to_restored_device":false,
        "pending":["compare_known_di_on_restored_hardware","check_levels_and_headroom",
        "external_signal_paths","scene_changes","expression_and_controllers","listening_comparison"]})
}
