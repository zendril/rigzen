//! The unsaved sequence is separate from the CREATE and detour plans.
//! Compare the actual working data and two later observations directly.
use super::*;

impl WorkingPlan {
    pub(crate) fn trial_requirements(
        target: &Definition,
        install: &Value,
        program: Option<u8>,
        stored: bool,
    ) -> Result<Value> {
        let no_roles = install["source_pairings"]
            .as_object()
            .is_some_and(|roles| roles.len() == 1 && roles.values().all(Value::is_null));
        let installed = &install["installed_h90"];
        let role = if let Some(slot) = program {
            ensure!(
                !stored && !no_roles,
                "a paired QC trial requires a normal placement and verified program"
            );
            let pc = on_load::resolve(target, installed, slot)?;
            json!({"program":slot,"channel":pc.channel,"program_change":pc.param3,
                "index":0,"manual":installed["pairings"]["manual"]})
        } else {
            ensure!(
                target.midi.is_empty() && no_roles && installed.is_null(),
                "a QC-only trial needs empty MIDI and no pairings. Supply the program and complete H90 evidence for a paired trial"
            );
            Value::Null
        };
        let via;
        let stage = if stored {
            via = ports::serial_stage(target)?;
            &via
        } else {
            target
        };
        Self::check_models(stage, install)?;
        let mut grid = BTreeMap::new();
        stage.visit_layout(|at, model, lane| {
            if lane.is_none() {
                grid.insert(at, model.id);
            }
        });
        ensure!(!grid.is_empty(), "QC trial needs at least one model");
        let route = paths::audit(stage);
        Ok(json!({"on_load":role,"grid":grid,"route":route,
            "stored_port_trial":stored.then(||ports::describe(stage,target))}))
    }

    /// Require the original intent, every readback and an exact receipt.
    /// The phase is always derived from the prior checked state.
    pub fn replay_completed(
        self,
        record: &[u8],
        receipt: &[u8],
        read: impl FnMut(usize) -> Result<VacantGrid>,
    ) -> Result<Self> {
        let n = self.steps.len();
        let run = self.checked_steps(record, n, read)?;
        ensure!(
            serde_json::to_vec_pretty(&run.completed_report()?)? == receipt,
            "QC phase receipt differs from its observations"
        );
        Self::preview(run.plan.evidence)
    }

    /// Verify the final dirty grid and two independently acquired snapshots.
    /// An inspection alone cannot establish delivery, saving or recall.
    pub fn check_trial(&self, first: &VacantGrid, second: &VacantGrid) -> Result<Value> {
        let e = &self.evidence;
        let goal = e.stored.as_deref().unwrap_or(&e.source);
        ensure!(
            self.steps.is_empty()
                && self.review["phase"] == "inspect"
                && e.current.dirty()
                && e.current.scene() == 'A'
                && e.current.working_title()?.is_empty(),
            "finish the entire unnamed QC trial on Scene A first"
        );
        ensure!(
            first.observed_us() < second.observed_us(),
            "QC trial reads are out of order"
        );
        e.confirm_same(first)?;
        e.confirm_same(second)?;
        let observations = [fingerprint(first)?, fingerprint(second)?];
        let expected = goal.encode()?;
        for v in [&e.current, first, second] {
            let mut seen = start::decode_working(v.working_grid())?;
            seen.name.clone_from(&goal.name);
            ensure!(
                seen.encode()? == expected,
                "QC working settings or MIDI differ from the complete trial source"
            );
        }
        let load = if goal.midi.is_empty() {
            Value::Null
        } else {
            self.observed_load()?
        };
        Ok(
            json!({"plan_id":e.install["plan_id"],"destination":e.position,
            "working_settings_match":true,"on_load":load,"observations":observations,
            "last_step_observation":fingerprint(&e.current)?,"active_scene":"A","dirty":true,
            "name_pending_create":true,"directory_records_unchanged":256,
            "stored_ports_checked":e.stored.is_some(),"physical_freshness_proven":false,
            "simulated_corrections":0,"saved":false,"audio_verified":false}),
        )
    }
}
