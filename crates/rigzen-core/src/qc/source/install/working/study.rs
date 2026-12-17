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
                current,
            },
            study: Some(layout),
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
        let count = self.steps.len();
        let inserts = self
            .steps
            .iter()
            .filter(|v| matches!(v, Action::Insert { .. }))
            .count();
        ensure!(
            inserts > 0
                && (self.study.is_some()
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
                && run
                    .plan
                    .study
                    .is_none_or(|layout| trace["profile"] == json!(layout))
                && observed.midi.is_empty()
                && observed.stomps.assignments.is_empty(),
            "unexpected layout or settings on the study grid"
        );
        compute::check_target(&observed)?;
        let controls = compare_defaults(source, &observed)?;
        let native = observed.encode()?;
        let defaults = crate::source::Source::draft(Some(&native), None, None, None, None)?;
        let defaults_yaml = defaults.yaml()?;
        let report = json!({"format":"rigzen.qc-model-study-verification","version":1,
            "build_id":id,"offline_only":true,"layout":trace["profile"],"journal_phase":run.plan.review["phase"],
            "receipt":receipt,"independent_grid_match":true,
            "independent_observation_sha256":fingerprint(&independent)?,
            "unchanged_directory_records":256,"insertion_readbacks":inserts,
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
pub(super) fn check_step(baseline: &Qc, step: &Action, current: &VacantGrid) -> Result<()> {
    match step {
        Action::Ports { row: 0 | 2, .. } => Ok(()),
        Action::Insert {
            row: row @ (0 | 2),
            column,
            ..
        } => {
            let observed = start::decode_working(current.working_grid())?;
            let cell = observed.rows[*row as usize].cells[*column as usize]
                .as_ref()
                .context("missing study cell")?;
            ensure!(
                start::simple(&cell.model) && cell.model.expression_bypass_info.is_empty(),
                "unexpected assignment or sidechain on inserted model"
            );
            let listed = baseline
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

fn compare_defaults(source: &Definition, observed: &Definition) -> Result<Value> {
    let details = capabilities(source, false, false)?;
    let mut models = BTreeMap::new();
    for (r, (row, actual)) in source.rows.iter().zip(&observed.rows).enumerate() {
        for (c, (requested, placed)) in row.cells.iter().zip(&actual.cells).enumerate() {
            let Some(target) = requested else {
                ensure!(placed.is_none(), "unexpected model on study grid");
                continue;
            };
            let at = format!("R{}C{}", r + 1, c + 1);
            let cell = placed.as_ref().context("missing inserted model")?;
            let expected = target.model.encode()?;
            let found = cell.model.encode()?;
            ensure!(
                expected.hash == found.hash && expected.params.len() == found.params.len(),
                "study model or control count changed"
            );
            let view = &details["models"][&at];
            let mut defaults = Vec::new();
            let mut writable = Vec::new();
            let mut blocked = Vec::new();
            for (i, (a, b)) in expected.params.iter().zip(&found.params).enumerate() {
                let control = &view["controls"][i];
                let expression = a.expression != b.expression
                    || a.expression_min != b.expression_min
                    || a.expression_max != b.expression_max;
                if a.encode_to_vec() == b.encode_to_vec() {
                    defaults.push(i);
                } else if expression
                    || control["build"] == "match_default"
                    || control["build"].is_null()
                {
                    blocked.push(
                        json!({"index":i,"key":control["key"],"expression_changed":expression,
                        "reason":control["reason"]}),
                    );
                } else {
                    writable.push(i);
                }
            }
            let bypass_meta = expected.bypass_expression == found.bypass_expression
                && expected.expression_bypass_info == found.expression_bypass_info;
            models.insert(
                at,
                json!({"model":expected.hash,"matching_parameters":defaults,
                "parameters_with_encoder":writable,"protected_mismatches":blocked,
                "bypass_metadata_match":bypass_meta,
                "bypass_matches":json!(target.bypass)==json!(cell.bypass),
                "bypass_encoder":view["bypass"]["build"],"source_bypass":target.bypass,
                "observed_bypass":cell.bypass}),
            );
        }
    }
    Ok(json!(models))
}
