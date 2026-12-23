//! One guarded QC-only editing session. All construction defaults come
//! from the device. Keep the physical proof separate from the editable
//! document, and never permit a session to select another slot on revision.
use super::super::tone::Tone;
use super::*;
use crate::{
    capture::{SelectionPermit, SelectionPlan},
    qc::models,
};

mod insertion;
pub use insertion::Insertion;

pub struct Start {
    review: Value,
    selection: SelectionPlan,
    tone: Tone,
    position: u8,
}

pub struct Placement {
    plan: WorkingPlan,
    tone: Tone,
}

/// Never deserialized. Rebuild only from verified physical observations.
pub struct Session {
    defaults: Definition,
    tone: Tone,
    revision: u32,
    evidence: Evidence,
}

pub struct Update {
    plan: WorkingPlan,
    defaults: Definition,
    tone: Tone,
    revision: u32,
}

fn checked_phase(
    plan: WorkingPlan,
    record: &[u8],
    receipt: &[u8],
    read: impl FnMut(usize) -> Result<VacantGrid>,
) -> Result<Evidence> {
    let n = plan.steps.len();
    let permit = plan.checked_steps(record, n, read)?;
    ensure!(
        serde_json::to_vec_pretty(&permit.completed_report()?)? == receipt,
        "tone receipt differs from the verified observations"
    );
    Ok(permit.plan.evidence)
}

fn approved(review: &Value, id: &str) -> Result<()> {
    ensure!(
        review["start_id"] == id,
        "stale tone start. Review the definition, target and selection"
    );
    Ok(())
}

impl Tone {
    pub fn start(&self, before: Qc, check: Qc, position: u8) -> Result<Start> {
        self.require_device_controls()?;
        if self.has_mic_controls() {
            self.check_mic_catalog(before.tone_catalog()?)?;
            self.check_mic_catalog(check.tone_catalog()?)?;
        }
        let prior = before.clean_local_position()?.0;
        let alternate = save::qc_alternate(&before).ok();
        let ids = self.required_models();
        let (selection, plugins) =
            before.tone_destination(check, position, self.name(), &self.id()?, &ids)?;
        let mut review = json!({"format":"rigzen.tone.start","version":1,"firmware":models::BOOK.firmware,
            "definition_id":self.id()?,"name":self.name(),"selection":selection,"from":prior,
            "position":position,"grid":self.grid(),"routing":self.routing(),"requested":self,
            "plugin_dependencies":plugins,"licenses_confirmed":false,"reads_h90":false,
            "qc_only_recall_available":alternate.is_some(),"max_preset_switches":1,
            "session_scope":"one blank, then settings only on its unnamed working grid",
            "saves":0,"discard":false,"midi_writes":false,"requires_muted_monitoring":true});
        review["start_id"] = digest(&serde_json::to_vec(&review)?).into();
        Ok(Start {
            review,
            selection,
            tone: self.clone(),
            position,
        })
    }
}

impl Start {
    pub fn review(&self) -> &Value {
        &self.review
    }
    pub fn selection(self, id: &str) -> Result<SelectionPermit> {
        approved(&self.review, id)?;
        Ok(self.selection.into_reviewed())
    }

    pub fn placement(self, id: &str, source: Qc, blank: VacantGrid) -> Result<Placement> {
        approved(&self.review, id)?;
        let p = self.selection.into_reviewed();
        let checked = p.verify_vacant(&source, &blank)?;
        ensure!(
            checked["observed"]["structural_checks_passed"] == true
                && blank.working_title()?.is_empty(),
            "the selected QC is not a verified unnamed, clean blank on Scene A"
        );
        crate::qc::wire::check_keys(blank.target_data().0, self.tone.name())?;
        let mut routed = start::decode_working(blank.working_grid())?;
        let base = routed.clone();
        self.tone.route(&mut routed)?;
        let (mut steps, existing) = compute::topology(&routed, &base)?;
        ensure!(existing.is_empty(), "unexpected model in starting grid");
        steps.extend(insert_cells(&routed, &self.tone.grid())?);
        for step in &steps {
            let approved = match step {
                Action::Ports { row: 0 | 2, .. } | Action::Insert { row: 0 | 2, .. } => true,
                Action::Insert { row: 3, column, .. } => self
                    .tone
                    .split()
                    .is_some_and(|p| (p.split..=p.mix).contains(&i32::from(*column))),
                Action::Split { row: 2, points } => self.tone.split().as_ref() == Some(points),
                _ => false,
            };
            ensure!(approved, "invalid tone placement");
            step.request(u64::MAX, 'A')?;
        }
        let mut review = json!({"format":"rigzen.tone.placement","version":1,"phase":"placement",
            "start_id":id,"grid":self.tone.grid(),"destination":self.position,
            "initial_observation_sha256":fingerprint(&blank)?,"request_count":steps.len(),
            "changes":steps,"working_only":true,"includes_save":false});
        if let Some(points) = self.tone.split() {
            review["split_and_merge_zero_based"] = json!([points.split, points.mix]);
        }
        review["build_id"] = digest(&serde_json::to_vec(&review)?).into();
        let install =
            json!({"plan_id":id,"firmware":models::BOOK.firmware,"source_sha256":self.tone.id()?});
        let evidence = Evidence {
            source: routed,
            stored: None,
            baseline: source,
            position: self.position,
            install,
            saved: None,
            current: blank,
        };
        let plan = WorkingPlan {
            purpose: Purpose::TonePlacement,
            evidence,
            steps,
            review,
        };
        Ok(Placement {
            tone: self.tone,
            plan,
        })
    }
}

fn insert_cells(base: &Definition, grid: &BTreeMap<String, u32>) -> Result<Vec<Action>> {
    let cells = grid
        .iter()
        .map(|(at, model)| {
            let (row, column) = crate::qc::source::grid_address(at)?;
            ensure!(
                base.rows[row].cells[column].is_none(),
                "the QC cell at {at} is occupied"
            );
            Ok((row as u8, column as u8, *model))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(compute::insertions(base, cells))
}

fn check_inserted(e: &mut Evidence, tone: &Tone, defaults: &Definition) -> Result<()> {
    let goal = tone.resolve(defaults)?;
    let catalog = e
        .baseline
        // The authenticated defaults concern the actual insertion. A
        // separately scoped factory selection is a later setting.
        .catalog_requirements(if tone.has_mic_selection() {
            defaults
        } else {
            &goal
        })
        .context("missing tone catalog")?;
    ensure!(
        catalog.get("required_selector_changes").is_none()
            && catalog["controls"]["issues"] == json!({}),
        "unresolved catalog control or selector"
    );
    e.install["preflight"] = json!({"target_evidence":{"source_models":catalog}});
    WorkingPlan::check_models(&goal, &e.install)?;
    e.source = goal;
    Ok(())
}

impl Placement {
    pub fn review(&self) -> &Value {
        self.plan.review()
    }
    pub fn authorize(self, id: &str) -> Result<WorkingPermit> {
        self.plan.authorize(id)
    }

    /// Check every port/insert step and a separate final reading. The
    /// returned session contains observed defaults for this placement only.
    pub fn verify(
        self,
        record: &[u8],
        receipt: &[u8],
        read: impl FnMut(usize) -> Result<VacantGrid>,
        independent: VacantGrid,
    ) -> Result<Session> {
        let mut e = checked_phase(self.plan, record, receipt, read)?;
        e.confirm_same(&independent)?;
        let defaults = start::decode_working(independent.working_grid())?;
        check_inserted(&mut e, &self.tone, &defaults)?;
        e.current = independent;
        Ok(Session {
            defaults,
            tone: self.tone,
            revision: 0,
            evidence: e,
        })
    }
}

impl Session {
    pub fn position(&self) -> u8 {
        self.evidence.position
    }

    pub fn status(&self) -> Result<Value> {
        let e = &self.evidence;
        let current = start::decode_working(e.current.working_grid())?;
        let [defaults, observed] =
            self.tone
                .observed_values(&self.defaults, &current, e.current.target_data().1);
        let mut status = json!({"format":"rigzen.tone.session","pending_manual_changes":[],"version":1,"mode":"qc","start_id":e.install["plan_id"],
            "revision":self.revision,"position":e.position,"definition_id":self.tone.id()?,
            "definition":self.tone,"working_sha256":digest(e.current.working_grid()),
            "observation_sha256":fingerprint(&e.current)?,"active_scene":e.current.scene(),
            "saved":false,"insertion_defaults":defaults,
            "working":observed,"h90_required":false});
        if self.revision > 0 {
            let catalog = e.current.target_data().1;
            self.tone.check_catalog(catalog)?;
            let delta = self.tone.diff(Some(&self.tone), &self.defaults, &current)?;
            status["pending_manual_changes"] = delta.report["pending_manual_changes"].clone();
            if status["pending_manual_changes"] != json!([]) {
                let proposed = delta
                    .manual_revision(&self.tone, &self.defaults, &current)
                    .and_then(|candidate| {
                        candidate.check_catalog(catalog)?;
                        candidate.yaml()
                    });
                status["manual_revision"] = crate::source::manual_proposal(proposed);
            }
        }
        Ok(status)
    }

    pub fn preview_cached(&self, tone: &Tone) -> Result<Value> {
        ensure!(self.revision > 0, "initial settings are still pending");
        if self.needs_insertion(tone) {
            let mut review = self.cached_insertion(tone)?;
            review["mode"] = json!("last_verified_qc");
            review["device_access"] = false.into();
            return Ok(review);
        }
        let current = start::decode_working(self.evidence.current.working_grid())?;
        tone.check_catalog(self.evidence.current.target_data().1)?;
        let mut report = tone
            .diff(Some(&self.tone), &self.defaults, &current)?
            .report;
        if tone.require_device_controls().is_err() {
            report["can_apply"] = false.into();
        }
        report["mode"] = json!("last_verified_qc");
        report["position"] = json!(self.position());
        report["device_access"] = false.into();
        Ok(report)
    }

    pub fn initial(self) -> Result<Update> {
        ensure!(self.revision == 0, "initial settings already verified");
        let tone = self.tone.clone();
        self.plan(&tone, false, false, None)
    }

    pub fn preview(self, tone: &Tone, observed: VacantGrid) -> Result<Update> {
        self.update(tone, observed, false)
    }

    /// Verify a historical operator trial. Never issues a new write permit.
    pub fn replay_mic_levels(self, tone: &Tone, observed: VacantGrid) -> Result<Update> {
        self.update(tone, observed, true)
    }

    fn update(mut self, tone: &Tone, observed: VacantGrid, mic_trial: bool) -> Result<Update> {
        ensure!(self.revision > 0, "verify the initial tone first");
        self.tone.require_continuation(tone)?;
        let changed = self.observe(observed)?;
        self.plan(tone, changed, mic_trial, None)
    }

    fn observe(&mut self, observed: VacantGrid) -> Result<bool> {
        let e = &mut self.evidence;
        e.baseline.check_vacant(&observed, e.position)?;
        ensure!(
            observed.observed_us() > e.current.observed_us()
                && observed.scene() == 'A'
                && observed.dirty()
                && observed.working_title()?.is_empty()
                && action::identity(e.current.working_grid())?
                    == action::identity(observed.working_grid())?,
            "QC working identity, order, Scene A, title or unsaved state changed"
        );
        let changed = !e.current.same_trial(&observed);
        e.current = observed;
        Ok(changed)
    }

    fn plan(
        self,
        tone: &Tone,
        changed: bool,
        mic_trial: bool,
        insertion: Option<&Value>,
    ) -> Result<Update> {
        if mic_trial {
            ensure!(
                self.revision > 0 && !changed,
                "microphone trial requires unchanged, previously verified working settings"
            );
            self.tone.check_mic_revision(tone)?;
        } else {
            self.tone.require_device_controls()?;
            tone.require_device_controls()?;
        }
        let catalog = self.evidence.current.target_data().1;
        self.tone.check_catalog(catalog)?;
        tone.check_catalog(catalog)?;
        let mut e = self.evidence;
        let current = start::decode_working(e.current.working_grid())?;
        let prior = (self.revision > 0).then_some(&self.tone);
        let delta = tone.diff(prior, &self.defaults, &current)?;
        WorkingPlan::check_models(&delta.goal, &e.install)?;
        let mut review = delta.report;
        let n = delta.steps.len();
        if mic_trial {
            ensure!(
                n <= 2
                    && delta.steps.iter().all(|action| matches!(action,
                Action::Setting {change:op @ Operation::Value {model,index,scene:None,..}}
                if sparse::exact_shared(op) && models::mic_level(*model,*index).is_some())),
                "unrelated operation blocked in microphone trial"
            );
            ensure!(
                review["can_apply"] == true && review["manual_changes"] == json!([]),
                "resolve any manual adjustments before testing microphone levels"
            );
            tone.replay_level_report(&mut review)?;
        }
        ensure!(n <= 998, "tone update exceeds journal capacity");
        let rev = self
            .revision
            .checked_add(1)
            .context("too many tone updates")?;
        review["format"] = json!("rigzen.tone.update");
        review["mode"] = json!("qc");
        review["working_changed_since_last_revision"] = changed.into();
        review["phase"] = json!(if n == 0 { "inspect" } else { "settings" });
        review["revision"] = json!(rev);
        review["destination"] = json!(e.position);
        review["start_id"] = e.install["plan_id"].clone();
        if let Some(placed) = insertion {
            review["previous_definition_id"] = placed["previous_definition_id"].clone();
            review["insertion_preview_id"] = placed["preview_id"].clone();
        } else {
            review["previous_definition_id"] = json!(self.tone.id()?);
        }
        // The preview survives a later read of exactly the same grid. The
        // write permit below additionally binds the new observation time.
        review["before_sha256"] = digest(e.current.working_grid()).into();
        review["preview_id"] = digest(&serde_json::to_vec(&review)?).into();
        review["initial_observation_sha256"] = json!(fingerprint(&e.current)?);
        review["build_id"] = digest(&serde_json::to_vec(&review)?).into();
        e.install["source_sha256"] = json!(tone.id()?);
        e.source = delta.goal;
        let plan = WorkingPlan {
            purpose: Purpose::Construction,
            evidence: e,
            review,
            steps: delta.steps,
        };
        Ok(Update {
            plan,
            defaults: self.defaults,
            tone: tone.clone(),
            revision: rev,
        })
    }

    fn require_applied(&self, tone: &Tone) -> Result<()> {
        ensure!(
            self.revision > 0 && self.tone.id()? == tone.id()?,
            "apply and verify this exact definition first"
        );
        let actual = start::decode_working(self.evidence.current.working_grid())?;
        tone.diff(Some(&self.tone), &self.defaults, &actual)?
            .save_ready()
    }

    pub fn resolve_sound(&self, expected: &str) -> Result<super::super::tone::Resolution> {
        self.require_applied(&self.tone)?;
        super::super::tone::Resolution::reviewed(
            "working",
            &self.tone,
            expected,
            self.evidence.current.working_grid(),
        )
    }

    pub fn save_plan(self, tone: &Tone) -> Result<SavePlan> {
        tone.require_device_controls()?;
        self.require_applied(tone)?;
        let plan = WorkingPlan::preview(self.evidence)?;
        plan.save_qc_only()
    }
}

impl Update {
    /// A revision accepting the player's observed settings must not turn
    /// into a write if the player moves a control back to its old value.
    /// Check fresh sessions only, without changing historical journal IDs.
    pub fn require_safe_adoption(&self, cached: &Value) -> Result<()> {
        let fresh = self.review();
        ensure!(
            fresh["definition_id"] == cached["definition_id"],
            "different QC revisions"
        );
        if cached["can_apply"] == true
            && cached["request_count"] == 0
            && cached["pending_manual_changes"] == json!([])
            && cached["manual_changes"]
                .as_array()
                .is_some_and(|m| !m.is_empty())
        {
            ensure!(
                fresh["can_apply"] == true
                    && fresh["request_count"] == 0
                    && fresh["pending_manual_changes"] == json!([]),
                "manual QC settings changed since the proposal. Review the last accepted definition on the current grid first. No edits sent"
            );
        }
        Ok(())
    }

    pub fn require_preview(&self, id: &str) -> Result<()> {
        ensure!(
            self.review()["preview_id"] == id && self.review()["can_apply"] == true,
            "stale or conflicted tone preview. Check the current settings again"
        );
        Ok(())
    }

    pub fn observed(&self) -> &VacantGrid {
        &self.plan.evidence.current
    }
    pub fn review(&self) -> &Value {
        self.plan.review()
    }
    pub fn authorize(self, id: &str) -> Result<WorkingPermit> {
        ensure!(
            self.plan.review["mic_level_trial"] != true,
            "historical level trials can only be replayed offline"
        );
        ensure!(
            self.plan.review["can_apply"] == true,
            "resolve the manual control conflict before applying"
        );
        self.plan.authorize(id)
    }

    /// No-op and adoption revisions have no intent or write journal.
    /// A distinct observation must still confirm the complete result.
    pub fn verify(
        self,
        record: Option<(&[u8], &[u8])>,
        read: impl FnMut(usize) -> Result<VacantGrid>,
        independent: VacantGrid,
    ) -> Result<Session> {
        ensure!(
            self.plan.review["can_apply"] == true,
            "unresolved tone conflict"
        );
        let mut e = if self.plan.steps.is_empty() {
            ensure!(
                record.is_none(),
                "unexpected write journal for unchanged tone"
            );
            self.plan.evidence
        } else {
            let (intent, receipt) = record.context("missing tone update journal")?;
            checked_phase(self.plan, intent, receipt, read)?
        };
        e.confirm_same(&independent)?;
        let mut actual = start::decode_working(independent.working_grid())?;
        actual.name.clone_from(&e.source.name);
        ensure!(
            independent.scene() == 'A'
                && independent.dirty()
                && independent.working_title()?.is_empty()
                && actual.encode()? == e.source.encode()?,
            "tone readback differs from the full projected grid"
        );
        e.current = independent;
        Ok(Session {
            defaults: self.defaults,
            tone: self.tone,
            revision: self.revision,
            evidence: e,
        })
    }
}
