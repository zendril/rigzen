//! A working build is not a save permit. Preserve the initial evidence,
//! enforce the exact phase order, and validate every intermediate grid.
use super::{action::Action, *};
use crate::{capture::Qc, digest, qc::wire::VacantGrid};

mod bypass;
mod ports;
mod save;
mod study;
pub(super) mod tone_session;
mod trial;
pub(super) use ports::rehearse_stored_ports;
pub(crate) use ports::retain_stored_ports;
pub use ports::{PortPlan, PortResult};
pub use save::{LeavePermit, SavePermit, SavePlan};
pub use study::{StudyPlan, StudyResult};

pub(super) fn stored_port_profile(d: &Definition) -> Option<Value> {
    ports::serial_stage(d).ok().map(|s| ports::describe(&s, d))
}

struct Evidence {
    source: Definition,
    // Only an explicitly requested, unsaved trial has a distinct final
    // port target. The serial stage is derived entirely from this target.
    stored: Option<Box<Definition>>,
    baseline: Qc,
    position: u8,
    install: Value,
    saved: Option<Box<crate::h90::install::Playlist>>,
    current: VacantGrid,
}

impl Evidence {
    fn confirm_same(&self, fresh: &VacantGrid) -> Result<()> {
        self.baseline.check_vacant(fresh, self.position)?;
        let last = &self.current;
        ensure!(
            fresh.observed_us() > last.observed_us()
                && fresh.scene() == last.scene()
                && fresh.dirty() == last.dirty()
                && fresh.same_trial(last)
                && fresh.target_data().0 == last.target_data().0,
            "QC selected grid, scene or directory changed since review"
        );
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Purpose {
    Construction,
    Models(StudyLayout),
    TonePlacement,
    Ports,
}
pub struct WorkingPlan {
    purpose: Purpose,
    evidence: Evidence,
    steps: Vec<Action>,
    review: Value,
}

pub struct WorkingPermit {
    plan: WorkingPlan,
    begun: bool,
    completed: usize,
}

fn fingerprint(v: &VacantGrid) -> Result<String> {
    Ok(digest(&serde_json::to_vec(&v.report(true)?)?))
}

impl WorkingPlan {
    pub(crate) fn new(
        source: Definition,
        baseline: Qc,
        position: u8,
        install: Value,
        saved: Option<Box<crate::h90::install::Playlist>>,
        current: VacantGrid,
    ) -> Result<Self> {
        Self::check_models(&source, &install)?;
        Self::preview(Evidence {
            source,
            stored: None,
            baseline,
            position,
            install,
            saved,
            current,
        })
    }

    fn check_models(source: &Definition, install: &Value) -> Result<()> {
        Self::check_catalog(install)?;
        compute::check_target(source)
    }

    fn check_catalog(install: &Value) -> Result<()> {
        let layouts = &install["preflight"]["target_evidence"]["source_models"];
        ensure!(
            layouts["listed_layouts_match"] == true
                && layouts["mic_selector_positions"]
                    == layouts["mic_selectors_matching_catalog_default"],
            "QC build requires a parsed matching catalog and known microphone defaults"
        );
        Ok(())
    }

    fn preview(evidence: Evidence) -> Result<Self> {
        let Evidence {
            source,
            position,
            install,
            current,
            ..
        } = &evidence;
        ensure!(
            current.scene() == 'A' && current.working_title()?.is_empty(),
            "working QC phase must start on unnamed scene A"
        );
        let base = start::decode_working(current.working_grid())?;
        let mut purpose = Purpose::Construction;
        let (phase, steps) = if ports::stage_complete(&evidence, &base)? {
            ("inspect", vec![])
        } else {
            let (routes, models) = compute::topology(source, &base)?;
            let edits = compute::settings(source, &base, routes.is_empty() && models.is_empty())?;
            if !routes.is_empty() {
                ("routing", routes)
            } else if !models.is_empty() {
                ("models", models)
            } else if !edits.is_empty() {
                ("settings", edits)
            } else if evidence.stored.is_some() {
                purpose = Purpose::Ports;
                ("stored_ports", ports::final_steps(&evidence, &base)?)
            } else {
                ("inspect", vec![])
            }
        };
        let mut scene = current.scene();
        for action in &steps {
            action.request(u64::MAX, scene)?;
            scene = action.scene_after(scene);
        }
        ensure!(scene == 'A', "QC build would not return to scene A");
        let mut review = json!({
            "format":"rigzen.qc-working-phase","version":1,
            "phase":phase,"destination":position,"firmware":install["firmware"],
            "source_sha256":install["source_sha256"],"installation_plan_id":install["plan_id"],
            "installation_name":source.name,"catalog_evidence":install["preflight"]["target_evidence"]["source_models"],"initial_observation_sha256":fingerprint(current)?,
            "current_grid_sha256":digest(current.working_grid()),"dirty":current.dirty(),
            "active_scene":current.scene(),"request_count":steps.len(),"changes":steps,
            "working_only":true,"includes_save":false,"includes_midi_writes":false,
            "includes_preset_selection":false,"name_on_create_only":true,
            "midi_matches":json!(source.midi)==json!(base.midi),
            "planned_midi":source.midi,"observed_midi":base.midi,
            "requires_muted_outputs":true,"audio_verified":false,"hardware_ready":false,
            "settings_match_except_name_and_midi":steps.is_empty(),
        });
        if let Some(goal) = evidence.stored.as_deref() {
            review["stored_port_trial"] = ports::describe(source, goal);
        }
        review["build_id"] = digest(&serde_json::to_vec(&review)?).into();
        Ok(Self {
            purpose,
            evidence,
            steps,
            review,
        })
    }

    /// Separate opt-in after the entire ordinary construction journal
    /// verifies, including its final return to A. This cannot run as a
    /// fallback or extra step of normal construction.
    pub fn on_load(mut self, program: u8) -> Result<Self> {
        let e = &self.evidence;
        ensure!(
            e.stored.is_none(),
            "stored port trials cannot configure MIDI"
        );
        ensure!(
            self.steps.is_empty()
                && self.review["phase"] == "inspect"
                && e.current.dirty()
                && e.current.scene() == 'A'
                && e.current.working_title()?.is_empty(),
            "finish and verify the unsaved QC construction on Scene A first"
        );
        let installed = &e.install["installed_h90"];
        let message = on_load::resolve(&e.source, installed, program)?;
        let current = e.current.working_grid();
        let expected = on_load::expected(current, message)?;
        let observed = start::decode_working(&expected)?;
        let mut target = e.source.clone();
        target.name.clone_from(&observed.name);
        ensure!(
            target.encode()? == observed.encode()?,
            "on-load insertion would leave other QC settings different"
        );
        let step = Action::OnLoad { message };
        let (_, preview) = step.request(1, 'A')?;
        step.request(u64::MAX, 'A')?;
        self.steps.push(step);
        let mut review = json!({
            "format":"rigzen.qc-on-load-plan","version":1,"phase":"on_load",
            "destination":e.position,"active_scene":"A","dirty":true,
            "firmware":e.install["firmware"],"installation_name":e.source.name,
            "source_sha256":e.install["source_sha256"],"installation_plan_id":e.install["plan_id"],
            "inspection_id":self.review["build_id"],"initial_observation_sha256":fingerprint(&e.current)?,
            "current_grid_sha256":digest(current),"expected_grid_sha256":digest(&expected),
            "on_preset_load":installed["pairings"]["on_preset_load"],
            "manual_pairing":installed["pairings"]["manual"],"load_index":0,
            "changes":self.steps,"request_count":1,"working_only":true,
            "includes_save":false,"includes_midi_writes":true,"includes_preset_selection":false,
            "direct_midi_send":false,"h90_access":false,"physical_recall_verified":false,
            "request_id_1_body_sha256":digest(&preview)
        });
        review["build_id"] = digest(&serde_json::to_vec(&review)?).into();
        self.review = review;
        Ok(self)
    }

    /// Resolve the actual working message against the previously verified
    /// playlist role. This does not establish delivery to the H90.
    pub fn observed_load(&self) -> Result<Value> {
        let e = &self.evidence;
        let installed = &e.install["installed_h90"];
        let pairing = &installed["pairings"]["on_preset_load"];
        let slot = pairing["slot"].as_u64().context("missing H90 slot")?;
        let observed = start::decode_working(e.current.working_grid())?;
        let message = on_load::resolve(&observed, installed, u8::try_from(slot)?)?;
        Ok(
            json!({"index":0,"channel":message.channel,"program_change":message.param3,
            "first_pc":pairing["first_pc"],"h90_program":slot,"other_active_midi_messages":0}),
        )
    }

    pub fn review(&self) -> &Value {
        &self.review
    }

    pub fn record(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec_pretty(&self.review)?)
    }

    pub fn authorize(self, id: &str) -> Result<WorkingPermit> {
        ensure!(
            self.review["build_id"] == id && !self.steps.is_empty(),
            "stale or empty QC working phase"
        );
        Ok(WorkingPermit {
            plan: self,
            begun: false,
            completed: 0,
        })
    }

    /// Continue only a fully observed, proper prefix of model insertions.
    /// No inferred delivery or implicit retry. The renewed plan starts at a
    /// later independent read and contains only the never-attempted suffix.
    pub fn continue_placement(
        self,
        record: &[u8],
        count: usize,
        read: impl FnMut(usize) -> Result<VacantGrid>,
        fresh: VacantGrid,
    ) -> Result<Self> {
        ensure!(
            count > 0
                && count < self.steps.len()
                && self
                    .steps
                    .iter()
                    .all(|s| matches!(s, Action::Insert { .. })),
            "expected a nonempty interrupted model placement with work remaining"
        );
        let suffix = serde_json::to_value(&self.steps[count..])?;
        let mut run = self.checked_steps(record, count, read)?;
        let original = run.plan.review["build_id"].clone();
        let prechecked = run.plan.prior_insertions()?;
        let anchor = fingerprint(run.current())?;
        run.plan.evidence.confirm_same(&fresh)?;
        run.plan.evidence.current = fresh;
        let mut next = Self::preview(run.plan.evidence)?;
        ensure!(
            next.review["phase"] == "models" && next.review["changes"] == suffix,
            "remaining QC model placements changed"
        );
        next.review["placement_continuation"] = json!({"original_build_id":original,
            "last_observation_sha256":anchor,"verified_insertions":prechecked+count,
            "independent_grid_match":true,"retry_permitted":false});
        next.review
            .as_object_mut()
            .context("invalid QC review")?
            .remove("build_id");
        next.review["build_id"] = digest(&serde_json::to_vec(&next.review)?).into();
        Ok(next)
    }

    /// Reconcile a settings journal which planned a separate final latch
    /// update. A full observed primary assignment satisfies both fields.
    /// This cannot produce a permit or bypass any prior readback.
    pub fn verify_automatic_latch(
        self,
        record: &[u8],
        count: usize,
        read: impl FnMut(usize) -> Result<VacantGrid>,
        fresh: VacantGrid,
    ) -> Result<Self> {
        let Some(Action::Setting {
            change: Operation::Stomp { mapping },
        }) = self.steps.last()
        else {
            anyhow::bail!("expected a final primary assignment")
        };
        ensure!(
            self.review["phase"] == "settings"
                && count == self.steps.len()
                && self.evidence.source.stomps.assignments.len() == 1
                && self
                    .evidence
                    .source
                    .stomps
                    .momentary
                    .get(&mapping.stomp_index)
                    == Some(&false),
            "expected all settings observed and a single unattempted latch"
        );
        // Recreate the earlier two-request review from trusted source data.
        // The old ID must match exactly. The pending command is never sent.
        let mut split = self.review.clone();
        split["changes"]
            .as_array_mut()
            .context("missing changes")?
            .push(json!(Action::Setting {
                change: Operation::Momentary {
                    index: mapping.stomp_index,
                    enabled: false
                }
            }));
        split["request_count"] = (count + 1).into();
        split
            .as_object_mut()
            .context("invalid QC review")?
            .remove("build_id");
        split["build_id"] = digest(&serde_json::to_vec(&split)?).into();
        ensure!(
            serde_json::to_vec_pretty(&split)? == record,
            "unexpected interrupted QC latch review"
        );
        let current = self.record()?;
        let mut done = self.replay(&current, read)?;
        ensure!(
            done.steps.is_empty() && done.review["phase"] == "inspect",
            "incomplete QC settings"
        );
        done.evidence.confirm_same(&fresh)?;
        done.evidence.current = fresh;
        Self::preview(done.evidence)
    }

    /// Verify the recorded observations in order, deriving each change
    /// again. Do not trust a completion flag or deserialize recorded steps.
    pub fn replay(
        self,
        record: &[u8],
        read: impl FnMut(usize) -> Result<VacantGrid>,
    ) -> Result<Self> {
        let n = self.steps.len();
        let run = self.checked_steps(record, n, read)?;
        run.completed_report()?;
        Self::preview(run.plan.evidence)
    }

    fn checked_steps(
        self,
        record: &[u8],
        n: usize,
        mut read: impl FnMut(usize) -> Result<VacantGrid>,
    ) -> Result<WorkingPermit> {
        ensure!(
            self.record()? == record,
            "QC working review does not match the recorded phase"
        );
        let id = self.review["build_id"]
            .as_str()
            .context("missing QC build ID")?
            .to_owned();
        let mut run = self.authorize(&id)?;
        run.begin(read(0)?)?;
        for i in 1..=n {
            run.accept(read(i)?)
                .with_context(|| format!("QC working observation {i}"))?;
        }
        Ok(run)
    }
}

impl WorkingPermit {
    pub fn record(&self) -> Result<Vec<u8>> {
        self.plan.record()
    }
    pub(crate) fn position(&self) -> u8 {
        self.plan.evidence.position
    }
    pub(crate) fn current(&self) -> &VacantGrid {
        &self.plan.evidence.current
    }
    pub(crate) fn count(&self) -> usize {
        self.plan.steps.len()
    }

    pub(crate) fn begin(&mut self, fresh: VacantGrid) -> Result<()> {
        ensure!(!self.begun, "QC working phase already started");
        self.plan.evidence.confirm_same(&fresh)?;
        self.plan.evidence.current = fresh;
        self.begun = true;
        Ok(())
    }

    pub(crate) fn next_scene(&self) -> Result<char> {
        Ok(self
            .plan
            .steps
            .get(self.completed)
            .context("no remaining QC step")?
            .scene_after(self.current().scene()))
    }

    pub(crate) fn request(&self, id: u64) -> Result<(u16, Vec<u8>)> {
        ensure!(self.begun, "QC working preflight is missing");
        self.plan
            .steps
            .get(self.completed)
            .context("no remaining QC step")?
            .request(id, self.current().scene())
    }

    pub(crate) fn accept(&mut self, observation: VacantGrid) -> Result<()> {
        ensure!(self.begun, "missing QC working preflight");
        let step = self
            .plan
            .steps
            .get(self.completed)
            .context("no remaining QC step")?;
        let old = self.current();
        old.require_successor(&observation)?;
        ensure!(
            observation.dirty() && observation.scene() == step.scene_after(old.scene()),
            "QC dirty flag or active scene differs after working update"
        );
        let source = &self.plan.evidence.source;
        if matches!(self.plan.purpose, Purpose::TonePlacement) {
            step.compare_placement(
                old.working_grid(),
                observation.working_grid(),
                &self.plan.review,
            )?;
        } else {
            step.compare(old.working_grid(), observation.working_grid(), source)?;
        }
        match self.plan.purpose {
            Purpose::Models(_) | Purpose::TonePlacement => {
                let parallel = matches!(self.plan.purpose, Purpose::TonePlacement)
                    && self.plan.review.get("split_and_merge_zero_based").is_some();
                study::check_step(&self.plan.evidence.baseline, step, &observation, parallel)?
            }
            Purpose::Ports => ensure!(
                matches!(
                    step,
                    Action::Ports {
                        row: 1 | 3,
                        input: 0,
                        output: 19
                    } | Action::Ports {
                        row: 2,
                        input: 1,
                        output: 19
                    }
                ),
                "unexpected reference port action"
            ),
            Purpose::Construction
                if matches!(
                    step,
                    Action::Insert { .. } | Action::Ports { .. } | Action::Split { .. }
                ) =>
            {
                let base = start::decode_working(observation.working_grid())?;
                let (ports, models) = compute::topology(source, &base)?;
                compute::settings(source, &base, ports.is_empty() && models.is_empty())?;
            }
            Purpose::Construction => {}
        }
        if matches!(self.plan.purpose, Purpose::Ports)
            && self.completed + 1 == self.count()
            && let Some(goal) = self.plan.evidence.stored.as_deref()
        {
            ports::exact(goal, &start::decode_working(observation.working_grid())?)?;
        }
        self.completed += 1;
        self.plan.evidence.current = observation;
        Ok(())
    }

    pub(crate) fn completed_report(&self) -> Result<Value> {
        ensure!(
            self.begun && self.completed == self.count() && self.current().scene() == 'A',
            "incomplete QC working phase"
        );
        let p = &self.plan.review;
        let load = matches!(self.plan.steps.as_slice(), [Action::OnLoad { .. }]);
        let mut result = json!({"format":"rigzen.qc-working-result","version":1,"build_id":p["build_id"],
            "phase":p["phase"],"destination":self.position(),"verified_requests":self.completed,
            "last_observation_sha256":fingerprint(self.current())?,"active_scene":"A","dirty":self.current().dirty(),
            "directory_unchanged":true,"saved":false,"preset_switched":false,"midi_written":load,
            "audio_verified":false,"complete_installation":false});
        if load {
            result["observed_on_load"] = self.plan.observed_load()?;
            result["direct_midi_send"] = false.into();
            result["physical_recall_verified"] = false.into();
        }
        Ok(result)
    }
}
