//! Explicit model-only experiment on an empty working grid. Use the same
//! target identity, request encoders, trial journal and single-change
//! readbacks as construction. There is no handoff to settings or save.
use super::*;

pub struct StudyPlan(WorkingPlan);

pub struct StudyResult {
    pub report: Value,
    pub defaults_yaml: String,
}

impl StudyPlan {
    pub(crate) fn new(
        source: Definition,
        baseline: Qc,
        position: u8,
        install: Value,
        current: VacantGrid,
        layout: StudyLayout,
    ) -> Result<Self> {
        WorkingPlan::check_catalog(&install)?;
        ensure!(
            install["can_stage"] == true
                && install["vacant_position"]["structural_checks_passed"] == true
                && !current.dirty()
                && current.scene() == 'A'
                && current.working_title()?.is_empty(),
            "study requires a verified empty, unnamed working grid on Scene A"
        );
        let blank = start::decode_working(current.working_grid())?;
        let gaps = source.installation_layout_gaps();
        ensure!(gaps.is_empty(), "unknown QC study model layout: {gaps:?}");
        let fixture = layout.fixture(&source, &blank)?;
        let (mut steps, insertions) = compute::topology(&fixture, &blank)?;
        ensure!(!insertions.is_empty(), "no models for this study");
        let ports = steps.len();
        steps.extend(insertions);
        for step in &steps {
            ensure!(
                matches!(
                    step,
                    Action::Ports { row: 0 | 2, .. } | Action::Insert { row: 0 | 2, .. }
                ),
                "a study may only route and place grid models"
            );
            step.request(u64::MAX, 'A')?;
        }
        let path = paths::audit(&source);
        let mut review = json!({
            "format":"rigzen.qc-model-study","version":1,"phase":"model_study",
            "source_sha256":install["source_sha256"],"installation_plan_id":install["plan_id"],
            "destination":position,"active_scene":"A","dirty":false,
            "firmware":install["firmware"],"source_name":install["original_name"],
            "study_name":source.name,"layout":layout,
            "source_ports":path["ports_by_row"],"study_ports":paths::audit(&fixture)["ports_by_row"],
            "source_build_blockers":compute::target_issues(&source,&path),
            "source_stomp_blockers":stomp::blockers(&source),
            "catalog_evidence":install["preflight"]["target_evidence"]["source_models"],
            "initial_observation_sha256":fingerprint(&current)?,
            "current_grid_sha256":digest(current.working_grid()),
            "port_requests":ports,"model_requests":steps.len()-ports,"request_count":steps.len(),
            "changes":steps,"working_only":true,"requires_muted_outputs":true,
            "uses_observed_defaults":true,"applies_source_settings":false,
            "includes_preset_selection":false,"includes_midi_writes":false,"includes_save":false,
            "h90_access":false,"hardware_ready":false,"audio_verified":false,
        });
        review["build_id"] = digest(&serde_json::to_vec(&review)?).into();
        Ok(Self(WorkingPlan {
            evidence: Evidence {
                source,
                baseline,
                position,
                install,
                saved: None,
                stored: None,
                current,
            },
            purpose: Purpose::Models(layout),
            steps,
            review,
        }))
    }

    pub fn review(&self) -> &Value {
        self.0.review()
    }
    pub fn authorize(self, id: &str) -> Result<WorkingPermit> {
        self.0.authorize(id)
    }

    /// Recompute every action and require an independently archived matching
    /// buffer before exporting any model defaults. Never load recorded steps.
    pub fn verify(
        self,
        id: &str,
        record: &[u8],
        read: impl FnMut(usize) -> Result<VacantGrid>,
        independent: VacantGrid,
    ) -> Result<StudyResult> {
        self.0.inspect_models(id, record, read, independent)
    }
}

impl WorkingPlan {
    // Only an internally regenerated continuation can have this field.
    // Counts in a supplied journal must never provide evidence on their own.
    pub(super) fn prior_insertions(&self) -> Result<usize> {
        let Some(prefix) = self.review().get("placement_continuation") else {
            return Ok(0);
        };
        let n = prefix["verified_insertions"]
            .as_u64()
            .context("missing placement prefix")?;
        ensure!((1..32).contains(&n), "invalid QC placement prefix");
        Ok(n as usize)
    }

    /// Recover reusable defaults from a model study or a completed
    /// insertion phase before any settings have been applied.
    pub fn inspect_models(
        self,
        id: &str,
        record: &[u8],
        read: impl FnMut(usize) -> Result<VacantGrid>,
        independent: VacantGrid,
    ) -> Result<StudyResult> {
        ensure!(
            self.review()["build_id"] == id,
            "stale model placement review"
        );
        let prior = self.prior_insertions()?;
        let count = self.steps.len();
        let inserts = self
            .steps
            .iter()
            .filter(|v| matches!(v, Action::Insert { .. }))
            .count();
        ensure!(
            inserts > 0
                && (matches!(self.purpose, Purpose::Models(_))
                    || (self.review()["phase"] == "models" && inserts == count)),
            "expected a model study or insertion phase"
        );
        let run = self.checked_steps(record, count, read)?;
        let receipt = run.completed_report()?;
        let evidence = &run.plan.evidence;
        evidence.confirm_same(&independent)?;
        let mut observed = start::decode_working(independent.working_grid())?;
        let source = &evidence.source;
        observed.name.clone_from(&source.name);
        let trace = paths::audit(&observed);
        ensure!(
            trace["status"] == "traced"
                && match run.plan.purpose {
                    Purpose::Models(layout) => trace["profile"] == json!(layout),
                    Purpose::Construction => true,
                    Purpose::Ports | Purpose::TonePlacement => false,
                }
                && observed.midi.is_empty()
                && observed.stomps.assignments.is_empty(),
            "unexpected layout or settings on the study grid"
        );
        compute::check_target(&observed)?;
        let controls = adapt::compare_defaults(source, &observed)?;
        ensure!(
            controls
                .as_object()
                .is_some_and(|cells| cells.len() == prior + inserts),
            "QC defaults require a verified insertion for every model"
        );
        let native = observed.encode()?;
        let defaults = crate::source::Source::draft(Some(&native), None, None, None, None)?;
        let defaults_yaml = defaults.yaml()?;
        let report = json!({"format":"rigzen.qc-model-study-verification","version":1,
            "build_id":id,"offline_only":true,"layout":trace["profile"],"journal_phase":run.plan.review["phase"],
            "receipt":receipt,"independent_grid_match":true,
            "independent_observation_sha256":fingerprint(&independent)?,
            "unchanged_directory_records":256,"insertion_readbacks":prior+inserts,
            "prior_insertion_readbacks":prior,"final_phase_insertion_readbacks":inserts,
            "defaults_definition_sha256":defaults.build()?.report["definition_sha256"],
            "study_layout_codes":observed.layout_codes,"source_layout_codes":source.layout_codes,
            "study_recompile_codes":observed.recompile_codes,"source_recompile_codes":source.recompile_codes,
            "study_firmware":observed.firmware,"source_firmware":source.firmware,
            "models":controls,"source_settings_applied":false,
            "saved":false,"audio_verified":false,"original_routing_verified":false,
            "source_reconstruction_verified":false,"device_write_allowed":false});
        Ok(StudyResult {
            report,
            defaults_yaml,
        })
    }
}

/// A successful insertion is evidence about one specific set of defaults.
/// Keep it separate from permissions to set an arbitrary value.
pub(super) fn check_step(plan: &WorkingPlan, step: &Action, current: &VacantGrid) -> Result<()> {
    let tone = matches!(plan.purpose, Purpose::TonePlacement);
    let parallel = tone && plan.review.get("split_and_merge_zero_based").is_some();
    match step {
        Action::Ports { row: 0 | 2, .. } => Ok(()),
        Action::Split { row: 2, .. } if parallel => Ok(()),
        Action::Insert { row, column, .. } if matches!(row, 0 | 2) || (*row == 3 && parallel) => {
            let mut observed = start::decode_working(current.working_grid())?;
            let (r, c) = (*row as usize, *column as usize);
            let cell = observed.rows[r].cells[c]
                .as_ref()
                .context("missing study cell")?;
            ensure!(
                start::simple(&cell.model) && cell.model.expression_bypass_info.is_empty(),
                "unexpected assignment or sidechain on inserted model"
            );
            // compare_placement already proved that every other block
            // is unchanged. Only the newly inserted block must still
            // have its factory microphones. The independent final read
            // checks the complete set of original insertion defaults.
            if tone {
                let inserted = observed.rows[r].cells[c].take();
                for lane in &mut observed.rows {
                    lane.cells.fill(None);
                }
                observed.rows[r].cells[c] = inserted;
            }
            let listed = plan
                .evidence
                .baseline
                .catalog_requirements(&observed)
                .context("missing checked catalog")?;
            ensure!(
                listed["listed_layouts_match"] == true
                    && listed["mic_selector_positions"]
                        == listed["mic_selectors_matching_catalog_default"]
                    && listed.get("required_selector_changes").is_none(),
                "inserted model differs from reviewed catalog or selector defaults"
            );
            Ok(())
        }
        _ => anyhow::bail!("unexpected operation in model study"),
    }
}
