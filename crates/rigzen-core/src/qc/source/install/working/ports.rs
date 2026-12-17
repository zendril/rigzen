//! Isolate port storage on a fully verified working grid. A reference
//! study reads the starting preset. A standalone trial derives both
//! layouts from one source. Neither can issue a save permit.
use super::*;

pub struct PortPlan(WorkingPlan);
pub struct PortResult {
    pub report: Value,
    pub observed_yaml: String,
}

fn ports(d: &Definition) -> [(u32, u32); 4] {
    d.rows.each_ref().map(|r| (r.input_port, r.output_port))
}

// Require matching controls, labels, assignments, lane settings, split
// points and bypass for all eight scenes. Explicitly retain the decisions
// already made in the serial build. Never transplant a block or DSP code.
fn compare_reference(trial: &Definition, reference: &Definition) -> Result<Value> {
    let trace = paths::audit(trial);
    ensure!(
        trace["status"] == "traced"
            && trace["profile"] == "linked_serial"
            && trial.midi.is_empty()
            && stomp::supported(trial),
        "expected a complete linked serial trial without MIDI"
    );
    ensure!(
        matches!(
            ports(reference),
            [(1, 16), (0, 0 | 19), (1 | 7, 19), (0, 0 | 19)]
        ) && ports(trial) != ports(reference),
        "outside the supported QC reference port study"
    );
    ensure!(
        !crate::firmware::check_qc_tags(&json!(reference.firmware))?
            && reference.firmware.oldest_compatible == crate::firmware::COROS,
        "expected current QC reference firmware"
    );
    let mut adjusted = reference.clone();
    adjusted.name.clone_from(&trial.name);
    adjusted.layout_codes = trial.layout_codes;
    adjusted.recompile_codes = trial.recompile_codes;
    adjusted
        .firmware
        .created
        .clone_from(&trial.firmware.created);
    let mut latches = vec![];
    for (&index, &mode) in &trial.stomps.momentary {
        if let std::collections::btree_map::Entry::Vacant(v) =
            adjusted.stomps.momentary.entry(index)
        {
            ensure!(!mode, "cannot assume a momentary switch");
            v.insert(false);
            latches.push(index);
        }
    }
    let mut notify = BTreeMap::new();
    for (i, (row, want)) in adjusted.rows.iter_mut().zip(&trial.rows).enumerate() {
        row.input_port = want.input_port;
        row.output_port = want.output_port;
        for (j, (cell, placed)) in row.cells.iter_mut().zip(&want.cells).enumerate() {
            if let (Some(c), Some(p)) = (cell, placed)
                && c.model.notify != p.model.notify
            {
                ensure!(
                    c.model.id == p.model.id
                        && c.model.notify.is_some()
                        && p.model.notify.is_some(),
                    "missing flag or unexpected model"
                );
                notify.insert(
                    format!("R{}C{}", i + 1, j + 1),
                    json!({"model":c.model.id,
                    "reference":c.model.notify,"trial":p.model.notify}),
                );
                c.model.notify = p.model.notify;
            }
        }
    }
    ensure!(
        adjusted.encode()? == trial.encode()?,
        "QC reference differs beyond the listed port, placement and switch choices"
    );
    let placement = |d: &Definition| {
        json!({"name":d.name,"created":d.firmware.created,
        "layout_codes":d.layout_codes,"recompile_codes":d.recompile_codes})
    };
    Ok(
        json!({"retained_trial_latches_missing_in_reference":latches,
        "retained_trial_notify":notify,"reference_placement":placement(reference),
        "trial_placement":placement(trial)}),
    )
}

// Only this complete port profile has independently matched the physical
// result of the serial construction and all final port changes. It has no
// signal-flow interpretation and is never accepted by the save planner.
const STORED: [(u32, u32); 4] = [(1, 16), (0, 19), (1, 19), (0, 19)];

pub(in crate::qc::source::install) fn serial_stage(target: &Definition) -> Result<Definition> {
    ensure!(ports(target) == STORED, "unreviewed QC stored port profile");
    ensure!(
        target.midi.is_empty()
            && target.recompile_codes == [0, 0]
            && [
                &target.firmware.created,
                &target.firmware.modified,
                &target.firmware.oldest_compatible
            ]
            .into_iter()
            .all(|tag| tag == crate::firmware::COROS),
        "stored port trials require a current QC-only definition without MIDI or recompile flags"
    );
    let mut stage = target.clone();
    for (row, (input, output)) in stage.rows.iter_mut().zip(paths::LINKED) {
        row.input_port = input;
        row.output_port = output;
    }
    ensure!(
        paths::audit(&stage)["profile"] == "linked_serial",
        "expected a serial QC placement without splits"
    );
    compute::check_target(&stage)?;
    Ok(stage)
}

fn port_steps(from: &Definition, to: &Definition) -> Result<Vec<Action>> {
    let mut steps = Vec::new();
    ensure!(
        ports(from)[0] == ports(to)[0],
        "first row changed before QC port study"
    );
    for row in [1u8, 3, 2] {
        let index = usize::from(row);
        let (input, output) = ports(to)[index];
        if ports(from)[index] != (input, output) {
            let op = Action::Ports { row, input, output };
            op.request(u64::MAX, 'A')?;
            steps.push(op);
        }
    }
    ensure!(!steps.is_empty(), "no port study changes");
    Ok(steps)
}

pub(super) fn exact(target: &Definition, seen: &Definition) -> Result<()> {
    let mut trial = seen.clone();
    trial.name.clone_from(&target.name);
    ensure!(
        trial.encode()? == target.encode()?,
        "QC working settings differ from the intended port trial"
    );
    Ok(())
}

pub(super) fn stage_complete(e: &Evidence, base: &Definition) -> Result<bool> {
    if let Some(goal) = e.stored.as_deref()
        && ports(base) == ports(goal)
    {
        exact(goal, base)?;
        return Ok(true);
    }
    Ok(false)
}

pub(super) fn final_steps(e: &Evidence, base: &Definition) -> Result<Vec<Action>> {
    let goal = e
        .stored
        .as_deref()
        .context("missing QC stored port target")?;
    exact(&e.source, base)?;
    port_steps(base, goal)
}

pub(super) fn describe(stage: &Definition, goal: &Definition) -> Value {
    json!({"via_ports":ports(stage),"final_ports":ports(goal),
        "input":"standalone_qc_source","requires_original_sound":false,
        "signal_flow_inferred":false,"save_supported":false,"audio_verified":false})
}

pub(in crate::qc::source::install) fn rehearse_stored_ports(
    goal: &Definition,
) -> Result<(Definition, Value)> {
    let derived = serial_stage(goal)?;
    let changes = port_steps(&derived, goal)?;
    let mut trial = describe(&derived, goal);
    trial["changes"] = json!(changes);
    trial["request_count"] = json!(changes.len());
    trial["route_status"] = paths::audit(goal)["status"].clone();
    Ok((derived, trial))
}

/// Convert a fully rehearsed serial placement into its standalone port
/// trial. The sound supplies all requested ports. The serial source must
/// be exactly reproducible without retaining the defaults file.
pub(crate) fn retain_stored_ports(
    original: &Definition,
    stage: &Definition,
    review: &mut Value,
) -> Result<Definition> {
    ensure!(
        review["settings_rehearsal"]["status"] == "matched_except_name_and_midi",
        "resolve the serial placement rehearsal before retaining stored ports"
    );
    let mut goal = stage.clone();
    for (r, (input, output)) in goal.rows.iter_mut().zip(ports(original)) {
        r.input_port = input;
        r.output_port = output;
    }
    let (derived, trial) = rehearse_stored_ports(&goal)?;
    ensure!(
        derived.encode()? == stage.encode()?,
        "the placement is not the required linked serial stage"
    );
    let route = paths::audit(&goal);
    review["stored_port_trial"] = trial;
    review["ports"] = json!(ports(&goal));
    review["working_build_blockers"] = json!(compute::target_issues(&goal, &route));
    Ok(goal)
}

impl WorkingPlan {
    pub(crate) fn stored_ports(
        target: Definition,
        baseline: Qc,
        position: u8,
        install: Value,
        current: VacantGrid,
    ) -> Result<Self> {
        let source = serial_stage(&target)?;
        Self::check_models(&source, &install)?;
        Self::preview(Evidence {
            source,
            stored: Some(Box::new(target)),
            baseline,
            position,
            install,
            saved: None,
            current,
        })
    }
}

impl WorkingPlan {
    /// The independent observation is required in addition to the replayed
    /// phase and the new exclusive preflight. It is never a source of changes.
    pub fn port_study(self, confirmed: VacantGrid) -> Result<PortPlan> {
        let e = &self.evidence;
        ensure!(
            self.review["phase"] == "inspect"
                && self.steps.is_empty()
                && self.review["midi_matches"] == true
                && self.review["settings_match_except_name_and_midi"] == true
                && e.saved.is_none()
                && e.stored.is_none()
                && e.install.get("installed_h90").is_none()
                && e.current.dirty()
                && e.current.scene() == 'A'
                && e.current.working_title()?.is_empty(),
            "finish and independently confirm a QC-only working grid before studying ports"
        );
        e.confirm_same(&confirmed)?;
        let (origin, name, scene) = e.baseline.clean_local_position()?;
        let raw = e.baseline.working_grid()?;
        let reference = Definition::read(raw)?;
        ensure!(
            scene == 'A' && origin != e.position && name == reference.name,
            "expected the starting named reference on scene A"
        );
        let mut observed = start::decode_working(confirmed.working_grid())?;
        observed.name.clone_from(&e.source.name);
        ensure!(
            observed.encode()? == e.source.encode()?,
            "QC inspection no longer matches source"
        );
        let decisions = compare_reference(&observed, &reference)?;
        let steps = port_steps(&observed, &reference)?;
        let mut review = json!({
            "format":"rigzen.qc-port-study","version":1,"phase":"port_study",
            "inspection_id":self.review["build_id"],"installation_plan_id":e.install["plan_id"],
            "source_sha256":e.install["source_sha256"],"firmware":e.install["firmware"],
            "destination":e.position,"reference_position":origin,"reference_grid_sha256":digest(raw),
            "initial_observation_sha256":fingerprint(&confirmed)?,
            "current_grid_sha256":digest(confirmed.working_grid()),"active_scene":"A","dirty":true,
            "trial_ports":ports(&observed),"reference_ports":ports(&reference),"differences":decisions,
            "changes":steps,"request_count":steps.len(),"working_only":true,"requires_muted_outputs":true,
            "includes_save":false,"includes_midi_writes":false,"includes_preset_selection":false,
            "h90_access":false,"signal_flow_inferred":false,"audio_verified":false,"hardware_ready":false,
        });
        review["build_id"] = digest(&serde_json::to_vec(&review)?).into();
        let mut evidence = self.evidence;
        evidence.current = confirmed;
        Ok(PortPlan(WorkingPlan {
            purpose: Purpose::Ports,
            evidence,
            steps,
            review,
        }))
    }
}

impl PortPlan {
    pub fn review(&self) -> &Value {
        self.0.review()
    }
    pub fn authorize(self, id: &str) -> Result<WorkingPermit> {
        self.0.authorize(id)
    }

    pub fn verify(
        self,
        id: &str,
        record: &[u8],
        read: impl FnMut(usize) -> Result<VacantGrid>,
        independent: VacantGrid,
    ) -> Result<PortResult> {
        ensure!(self.review()["build_id"] == id, "stale QC port study");
        let n = self.0.steps.len();
        let run = self.0.checked_steps(record, n, read)?;
        let receipt = run.completed_report()?;
        let evidence = &run.plan.evidence;
        evidence.confirm_same(&independent)?;
        let mut observed = start::decode_working(independent.working_grid())?;
        let reference = Definition::read(evidence.baseline.working_grid()?)?;
        let mut expected = evidence.source.clone();
        observed.name.clone_from(&expected.name);
        expected.layout_codes = observed.layout_codes;
        for (row, (input, output)) in expected.rows.iter_mut().zip(ports(&reference)) {
            row.input_port = input;
            row.output_port = output;
        }
        ensure!(
            expected.encode()? == observed.encode()?,
            "port study changed unrelated settings"
        );
        let native = observed.encode()?;
        let source = crate::source::Source::draft(Some(&native), None, None, None, None)?;
        let observed_yaml = source.yaml()?;
        let standalone = serial_stage(&observed).is_ok_and(|stage| {
            exact(&stage, &evidence.source).is_ok()
                && port_steps(&stage, &observed)
                    .is_ok_and(|steps| json!(steps) == run.plan.review["changes"])
        });
        let report = json!({"standalone_serial_stage_and_port_requests_match":standalone,
            "format":"rigzen.qc-port-study-verification","version":1,
            "receipt":receipt,"offline_only":true,"build_id":id,
            "independent_observation_sha256":fingerprint(&independent)?,
            "observed_definition_sha256":source.build()?.report["definition_sha256"],
            "independent_grid_match":true,"unchanged_directory_records":256,
            "reference_ports_match":true,"ports":ports(&observed),"observed_layout_codes":observed.layout_codes,
            "observed_recompile_codes":observed.recompile_codes,
            "retained_differences":run.plan.review["differences"],
            "route_status":paths::audit(&observed)["status"],
            "trial_settings_preserved":true,"signal_flow_inferred":false,"audio_verified":false,
            "reference_reconstruction_verified":false,"saved":false,"device_write_allowed":false});
        Ok(PortResult {
            report,
            observed_yaml,
        })
    }
}
