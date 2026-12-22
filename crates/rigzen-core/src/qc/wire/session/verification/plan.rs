use super::*;
use crate::qc::source::repository::Trial;
use std::collections::BTreeMap;

pub(super) mod coupled;
pub(super) mod gated;
pub(super) mod looper;
mod unverified;

#[derive(Serialize)]
pub(super) struct Revision {
    pub id: String,
    pub blocks: BTreeMap<u8, Trial>,
}

pub struct VerificationPlan {
    pub(super) structure: Option<structure::StructuralTest>,
    pub(super) microphones: microphones::Menus,
    pub(super) source: VacantGrid,
    pub(super) spare: u8,
    pub(super) isolation: Isolation,
    pub(super) trials: Vec<Trial>,
    pub(super) revisions: Vec<Revision>,
    pub(super) approval: String,
    review: Value,
}

impl VerificationPlan {
    pub(super) fn records_scalar_grids(&self) -> bool {
        matches!(
            self.review["version"].as_u64(),
            Some(6 | 7 | 9..=12 | 17 | 19)
        )
    }
    /// Separately approved reversible tests for switches, exact choices
    /// and controls with a single binary dependency. Never clear edits.
    pub fn extended(
        source: VacantGrid,
        spare: u8,
        ids: &[u32],
        per_model: usize,
        isolation: Isolation,
    ) -> Result<Self> {
        Self::for_schema(source, spare, ids, per_model, false, isolation, 6)
    }

    /// Isolated shared mic levels, mic switches and visible room controls.
    pub fn cabinet(
        source: VacantGrid,
        spare: u8,
        ids: &[u32],
        isolation: Isolation,
    ) -> Result<Self> {
        Self::for_schema(source, spare, ids, 0, false, isolation, 11)
    }

    /// Hidden shared room parameters only. A trial proves exact values,
    /// never an audible effect, plugin authorization or a scene assignment.
    pub fn hidden_room(
        source: VacantGrid,
        spare: u8,
        ids: &[u32],
        isolation: Isolation,
    ) -> Result<Self> {
        Self::for_schema(source, spare, ids, 0, false, isolation, 17)
    }

    /// Verify both mic switches separately, with a reversal after each.
    pub fn mic_bypass(
        source: VacantGrid,
        spare: u8,
        id: u32,
        isolation: Isolation,
    ) -> Result<Self> {
        Self::for_schema(source, spare, &[id], 0, false, isolation, 10)
    }

    /// V19 tests an exact pair for each reviewed hidden delay or reverb
    /// control. Meter data, linked switches and transport are excluded.
    pub fn hidden_effects(
        source: VacantGrid,
        spare: u8,
        ids: &[u32],
        isolation: Isolation,
    ) -> Result<Self> {
        Self::for_schema(source, spare, ids, 0, false, isolation, 19)
    }

    /// A separate approval for plugin blocks observed bypassed on insertion.
    /// Require all eight flags set before briefly inverting and restoring them.
    pub fn inserted_bypass(
        source: VacantGrid,
        spare: u8,
        ids: &[u32],
        isolation: Isolation,
    ) -> Result<Self> {
        Self::for_schema(source, spare, ids, 0, false, isolation, 12)
    }

    /// Exercise shared bypass on ordinary numeric blocks. Both
    /// transitions require full readbacks and the batch must finish cleanly.
    pub fn bypass_only(
        source: VacantGrid,
        spare: u8,
        ids: &[u32],
        isolation: Isolation,
    ) -> Result<Self> {
        Self::for_schema(source, spare, ids, 0, false, isolation, 9)
    }

    pub fn new(
        source: VacantGrid,
        spare: u8,
        ids: &[u32],
        per_model: usize,
        discard_existing: bool,
        isolation: Isolation,
    ) -> Result<Self> {
        Self::for_schema(
            source,
            spare,
            ids,
            per_model,
            discard_existing,
            isolation,
            8,
        )
    }

    pub(super) fn for_schema(
        source: VacantGrid,
        spare: u8,
        ids: &[u32],
        per_model: usize,
        discard_existing: bool,
        isolation: Isolation,
        version: u8,
    ) -> Result<Self> {
        ensure!(
            source.position() != spare && source.scene() == 'A',
            "select a distinct blank alternate and start on scene A"
        );
        ensure!(
            source.dirty() == discard_existing,
            "resolve unsaved edits or explicitly authorize their loss with --discard-existing for this exact backup only"
        );
        ensure!(
            isolation.h90_slot.is_none(),
            "no external gear in a QC verification"
        );
        ensure!(per_model <= 128, "invalid per-model limit");
        let (listing, raw) = source.target_data();
        directory::vacant(listing, spare)?;
        let initial = source.report(false)?;
        ensure!(
            initial["nonempty_midi_records"] == 0 && initial["stomp_mappings"] == 0,
            "starting QC grid has assignments"
        );
        if !discard_existing {
            require_blank(&source)?;
        }
        let catalog = crate::qc::Catalog::from_target(raw)?;
        ensure!(
            matches!(version, 1..=6 | 8..=12 | 17 | 19)
                && (!matches!(version, 5 | 6 | 9..=12 | 17 | 19) || !discard_existing)
                && (version != 10 || (per_model == 0 && ids.len() == 1))
                && (!matches!(version, 9 | 11 | 12 | 17 | 19)
                    || (per_model == 0 && (1..=16).contains(&ids.len()))),
            "unsupported QC trial"
        );
        let selected = if ids.is_empty() && matches!(version, 5 | 6) {
            catalog.extended_candidates()
        } else if ids.is_empty() {
            catalog.grid_candidates()
        } else {
            ids.to_vec()
        };
        ensure!(
            !selected.is_empty()
                && selected.len() <= 1024
                && selected
                    .iter()
                    .collect::<std::collections::BTreeSet<_>>()
                    .len()
                    == selected.len(),
            "use a bounded list of distinct QC model IDs"
        );
        let mut trials = vec![];
        for &id in &selected {
            let mut trial = if version == 17 {
                catalog.room_trial(id)?
            } else if version == 11 {
                catalog.cabinet_trial(id)?
            } else if version == 10 {
                catalog.mic_bypass_trial(id)?
            } else if version == 19 {
                catalog.effects_trial(id)?
            } else if version == 12 {
                let mut t = catalog.ordinary_bypass_trial(id)?;
                ensure!(
                    t.plugin && catalog.spec(id)?.generated(),
                    "use a generated QC plugin with a bypassed insertion"
                );
                // A bypass trial pins its required initial mask here.
                t.bypass = Some(true);
                t
            } else if version == 9 {
                catalog.ordinary_bypass_trial(id)?
            } else {
                catalog.trial_for_schema(id, version)?
            };
            ensure!(
                !matches!(version, 5 | 6) || !trial.probes.is_empty(),
                "no additional QC trial controls on model {id}"
            );
            if per_model != 0 {
                trial.probes.truncate(per_model);
            }
            trials.push(trial);
        }
        // V8 adds calibrated parametric band gains. Preserve the exact v4
        // approval for unaffected models and reconstruct v4 without them.
        let version = if version == 8 && !trials.iter().any(Trial::has_band_gains) {
            4
        } else {
            version
        };
        let controls = trials.iter().map(|t| t.probes.len()).sum::<usize>();
        let mut review = json!({"format":"rigzen.qc.verification","version":version,"firmware":crate::firmware::COROS,
            "rehearsal":rehearse::check(&trials)?,
            "start":initial,"alternate":spare,"discard_existing":discard_existing,
            "isolation":isolation,"cell":"R3C1","disconnected_row":true,"models":trials.len(),
            "catalog_sha256":catalog.draft_sha(),"max_control_tests":controls,
            "plugin_models":trials.iter().filter(|t|t.plugin).count(),
            "max_parameter_writes":2*controls,"model_ids":selected,"per_model":per_model,
            "saved_preset_writes":0,"audio_playback":false,
            "method":"Insert on an isolated row, check shared numeric settings, restore them and clear only this test grid by selecting a vacant slot. Return to the initial blank position."});
        if version == 5 {
            review["method"] = json!(
                "Test shared switches, exact choices and dependent settings on the disconnected row. Require insertion, change and full reversal readbacks. No asset, transport, audio or preset operations."
            );
        }
        if matches!(version, 6 | 19) {
            gated::review(&trials, &mut review)?;
        }
        if version == 19 {
            review["hidden_effects"] = true.into();
            review["measured_values_only"] = true.into();
            review["audio_verified"] = false.into();
            review["controls"] = json!(trials.iter().map(|t|Ok(json!({
                "id":t.id,"plugin_dependencies":catalog.spec(t.id)?.plugins,
                "settings":t.probes.iter().map(|p|json!({"index":p.index,"key":p.key,"unit":p.unit,
                    "test":p.tested_value(),"expected_start":p.measured_start})).collect::<Vec<_>>()
            }))).collect::<Result<Vec<_>>>()?);
            review["method"] = json!(
                "Verify all hidden effect starting values before changing a shared delay or reverb setting. Restore the full disconnected grid after each change. No meter, scene, bypass or audio operations."
            );
        }
        if matches!(version, 11 | 17) {
            gated::review(&trials, &mut review)?;
            review["method"] = json!(
                "Check visible cabinet controls one at a time on a disconnected row. Read and reverse each shared mic level, mic bypass or room setting separately. No IR selection, grid mode, plugin mode or block bypass edits."
            );
            review["controls"] = json!(
                trials
                    .iter()
                    .map(|t| json!({
                        "id":t.id,
                        "settings":t.probes.iter().map(|p| json!({
                            "key":p.key,"index":p.index,"unit":p.unit,"test":p.tested_value()
                        })).collect::<Vec<_>>()
                    }))
                    .collect::<Vec<_>>()
            );
        }
        if version == 17 {
            review["hidden_room"] = true.into();
            review["measured_values_only"] = true.into();
            review["audio_verified"] = false.into();
            review["plugin_dependencies"] = json!(
                selected
                    .iter()
                    .map(|&id| { Ok(json!({"model":id,"requires":catalog.spec(id)?.plugins})) })
                    .collect::<Result<Vec<_>>>()?
            );
            review["method"] = json!(
                "Check all five hidden defaults and plugin mode or empty loader before any change. Test and reverse one shared setting at a time on a disconnected row. No audio, assets, plugin mode or room switch edits."
            );
        }
        if version == 10 {
            review["method"] = json!(
                "Verify both microphone switches on a disconnected cabinet. Bypass one microphone at a time, check the grid and restore it before the next change."
            );
        }
        if version == 12 {
            review["initial_bypassed"] = true.into();
            review["method"] = json!(
                "Require a bypassed plugin insertion on the disconnected row. Enable it once across all eight scenes, check the full grid, restore the original bypass and return to the clean start. This does not establish a license or test audio."
            );
        }
        if version == 9 {
            review["method"] = json!(
                "Insert each isolated block, invert shared bypass across all eight scenes and reverse it. Check both readbacks and return to the original blank."
            );
        }
        if version >= 2 {
            let ids = trials
                .iter()
                .filter(|t| t.bypass_test)
                .map(|t| t.id)
                .collect::<Vec<_>>();
            review["max_bypass_writes"] = (2 * ids.len()).into();
            review["bypass_only_ids"] = json!(ids);
        }
        if version >= 3 {
            review["asset_selection"] = false.into();
            review["looper_transport"] = false.into();
            review["port_writes"] = 0.into();
        }
        if trials.len() == 1 {
            review["trial"] = serde_json::to_value(&trials[0])?;
        }
        let approval = crate::digest(&serde_json::to_vec(&(
            &review,
            &trials,
            source.report(true)?,
        ))?);
        review["plan_id"] = approval.clone().into();
        Ok(Self {
            source,
            spare,
            isolation,
            trials,
            structure: None,
            microphones: BTreeMap::new(),
            revisions: vec![],
            approval,
            review,
        })
    }

    /// After an interrupted test, select a vacant slot without repeating
    /// any edit. The approval binds the exact newly read unsaved grid.
    pub fn clear_test(source: VacantGrid, spare: u8, isolation: Isolation) -> Result<Self> {
        ensure!(
            source.dirty()
                && source.position() != spare
                && source.scene() == 'A'
                && isolation.h90_slot.is_none(),
            "expected the unsaved test buffer and a distinct vacant destination"
        );
        directory::vacant(source.target_data().0, spare)?;
        let start = source.report(false)?;
        ensure!(
            start["nonempty_midi_records"] == 0 && start["stomp_mappings"] == 0,
            "starting QC grid has assignments"
        );
        let catalog = crate::qc::Catalog::from_target(source.target_data().1)?;
        let mut review = json!({"format":"rigzen.qc.clear-test","version":1,"start":start,
            "alternate":spare,"discard_existing":true,"isolation":isolation,"catalog_sha256":catalog.draft_sha(),
            "models":0,"saved_preset_writes":0,"audio_playback":false,
            "method":"Discard the exact archived unsaved grid and finish on the alternate blank. No model edits."});
        let approval = crate::digest(&serde_json::to_vec(&(&review, source.report(true)?))?);
        review["plan_id"] = approval.clone().into();
        Ok(Self {
            source,
            spare,
            isolation,
            trials: vec![],
            structure: None,
            microphones: BTreeMap::new(),
            revisions: vec![],
            approval,
            review,
        })
    }

    /// One bounded, reversible edit, never an adjustment to an existing preset.
    pub fn structure(
        source: VacantGrid,
        spare: u8,
        kind: structure::StructuralTest,
        isolation: Isolation,
    ) -> Result<Self> {
        Self::structural_test(source, spare, kind, isolation, false)
    }

    /// Exercise exactly one operation on both branches of a disconnected split.
    pub fn parallel_structure(
        source: VacantGrid,
        spare: u8,
        kind: structure::StructuralTest,
        isolation: Isolation,
    ) -> Result<Self> {
        Self::structural_test(source, spare, kind, isolation, true)
    }

    fn structural_test(
        source: VacantGrid,
        spare: u8,
        kind: structure::StructuralTest,
        isolation: Isolation,
        parallel: bool,
    ) -> Result<Self> {
        let mut plan = Self::new(source, spare, kind.models(), 0, false, isolation)?;
        plan.structure = Some(kind);
        let review = structure::review(&plan, kind, parallel)?;
        plan.complete_trial(review)
    }

    /// Pin one cabinet and its two channel-specific operator menus.
    pub fn microphones(
        source: VacantGrid,
        spare: u8,
        model: u32,
        menu_bytes: &[u8],
        isolation: Isolation,
    ) -> Result<Self> {
        crate::check_size(menu_bytes)?;
        let catalog = crate::qc::Catalog::from_target(source.target_data().1)?;
        let menus = crate::qc::catalog_mic::menus(&catalog, model, menu_bytes)?;
        let mut plan = Self::new(source, spare, &[model], 0, false, isolation)?;
        plan.microphones = menus;
        let review = microphones::review(&plan)?;
        plan.complete_trial(review)
    }

    /// One declared continuous setting on one generated grid block. The trial
    /// never changes the QC scene pointer or the blank's signal path.
    pub fn scene_control(
        source: VacantGrid,
        spare: u8,
        model: u32,
        key: &str,
        isolation: Isolation,
    ) -> Result<Self> {
        let mut plan = Self::new(source, spare, &[model], 0, false, isolation)?;
        let catalog = crate::qc::Catalog::from_target(plan.source.target_data().1)?;
        let spec = catalog.spec(model)?;
        ensure!(
            spec.generated() && !matches!(spec.category, 13 | 14 | 27 | 29),
            "expected an ordinary generated QC model"
        );
        plan.trials[0].probes.retain(|p| p.key == key);
        let review = scene_control::review(&plan)?;
        plan.complete_trial(review)
    }

    pub(super) fn needs_complete_journal(&self) -> bool {
        self.structure.is_some()
            || self.review["format"] == microphones::FORMAT
            || self.review["format"] == coupled::FORMAT
            || self.review["format"] == looper::FORMAT
            || self.review["format"] == scene_control::FORMAT
            || self.review["format"] == scene_control::TWO_SWITCH
    }

    pub(super) fn complete_trial(mut self, mut review: Value) -> Result<Self> {
        self.approval = crate::digest(&serde_json::to_vec(&(
            &review,
            &self.trials,
            self.source.report(true)?,
        ))?);
        review["plan_id"] = self.approval.clone().into();
        self.review = review;
        Ok(self)
    }

    pub fn review(&self) -> &Value {
        &self.review
    }

    /// Independently revalidate each complete definition against the pinned
    /// repository. The physical signal path is never touched by this test.
    pub fn for_tone(
        source: VacantGrid,
        spare: u8,
        docs: &[Vec<u8>],
        isolation: Isolation,
        measurements: Option<&crate::qc::Catalog>,
    ) -> Result<Self> {
        use crate::qc::source::install::tone::Draft;
        ensure!(
            (1..=32).contains(&docs.len()),
            "expected one to 32 tone definitions"
        );
        let target = crate::qc::Catalog::from_target(source.target_data().1)?;
        let catalog = measurements.unwrap_or(&target);
        ensure!(
            catalog.target_sha()? == target.draft_sha(),
            "measurements differ from the target catalog"
        );
        catalog.check_trial_device(source.device())?;
        let mut revisions: Vec<Revision> = vec![];
        let mut settings = 0;
        let mut selectors = 0;
        for bytes in docs {
            let draft = Draft::parse(bytes, catalog)?;
            let mut blocks = BTreeMap::new();
            for (column, (id, controls, bypass, assets)) in draft.isolated_settings()? {
                ensure!(
                    !matches!(id, 13000..=13008 | 27000),
                    "test external routes and Looper X individually with --id"
                );
                let mut t = catalog.requested_trial(id, &controls, bypass)?;
                selectors += catalog.bind_assets(&mut t, &assets)?;
                if let Some(first) = revisions.first() {
                    let original = first
                        .blocks
                        .get(&column)
                        .context("QC revision added a column")?;
                    ensure!(
                        original.id == id
                            && original.bypass.is_some() == t.bypass.is_some()
                            && original
                                .probes
                                .iter()
                                .map(|p| p.index)
                                .eq(t.probes.iter().map(|p| p.index)),
                        "QC revisions must keep the same models and setting keys"
                    );
                }
                settings += t.probes.len() + usize::from(t.bypass.is_some());
                blocks.insert(column, t);
            }
            ensure!(
                revisions
                    .first()
                    .is_none_or(|first| first.blocks.len() == blocks.len()),
                "QC revision removed blocks"
            );
            revisions.push(Revision {
                id: draft.id()?,
                blocks,
            });
        }
        let first = &revisions[0];
        let ids = first
            .blocks
            .values()
            .map(|t| t.id)
            .collect::<std::collections::BTreeSet<_>>();
        let ids = ids.into_iter().collect::<Vec<_>>();
        let mut plan = Self::new(source, spare, &ids, 0, false, isolation)?;
        let rehearsal = rehearse::tone(&revisions)?;
        plan.review = json!({"format":"rigzen.qc.tone-verification","version":1,
            "start":plan.source.report(false)?,"alternate":spare,
            "firmware":crate::firmware::COROS,"catalog_sha256":target.draft_sha(),
            "isolation":isolation,"disconnected_row":3,"rehearsal":rehearsal,
            "models":first.blocks.len(),"max_parameter_writes":settings+first.blocks.values().map(|t|t.probes.len()+usize::from(t.bypass.is_some())).sum::<usize>(),
            "revisions":revisions,"saved_preset_writes":0,"audio_playback":false,
            "method":"Test row 1 on disconnected row 3. Insert once, apply only requested differences, verify each replay is a no-op, reverse settings and return to the original blank."});
        if catalog.draft_sha() != target.draft_sha() {
            plan.review["authoring_catalog_sha256"] = catalog.draft_sha().into();
        }
        if selectors > 0 {
            plan.review["version"] = 4.into();
            plan.review["library_sha256"] = json!(
                catalog
                    .library()
                    .context("missing QC asset library")?
                    .sha256
            );
            plan.review["max_selector_writes"] = selectors.into();
            plan.review["library_writes"] = 0.into();
            plan.review["method"]="Apply resolved local files and shared controls on disconnected row 3. Check each change, reverse controls and remove temporary blocks by returning to a clean blank.".into();
        }
        plan.approval = crate::digest(&serde_json::to_vec(&(
            &plan.review,
            plan.source.report(true)?,
        ))?);
        plan.review["plan_id"] = plan.approval.clone().into();
        plan.revisions = revisions;
        Ok(plan)
    }

    pub fn approve(self, id: &str) -> Result<VerificationPermit> {
        ensure!(id == self.approval, "wrong QC verification plan ID");
        Ok(VerificationPermit(self))
    }
}

pub struct VerificationPermit(pub(super) VerificationPlan);

pub(super) fn require_blank(grid: &VacantGrid) -> Result<()> {
    let review = blank_review(grid, grid.report(false)?);
    ensure!(
        review["structural_checks_passed"] == true,
        "unusable blank: {}",
        review["blockers"]
    );
    let p = crate::qc::decode_binary(grid.working_grid())?;
    ensure!(
        p.chains[2].in_portid == 0
            && p.chains[2].out_portid == 0
            && p.chains
                .iter()
                .all(|r| r.models.iter().all(|m| m.hash == 0)),
        "verification requires a disconnected row 3 and no blocks"
    );
    Ok(())
}
