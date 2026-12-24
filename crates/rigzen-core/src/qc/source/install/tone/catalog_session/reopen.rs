//! A named selection can have a verified SAVE and recall or a clean,
//! twice-observed adopted baseline. Neither grants vacant-grid permissions.
//! Both new and reopened sessions use Binding, Delta and Step.
use super::*;
use crate::qc::{
    sweep::Isolation,
    wire::{CatalogSaveEvidence, CatalogSavePlan, CreatedGrid},
};

mod adopt;
mod plugins;

// A variation receives its own verified recall. Its inherited, opaque
// baseline still does not establish new insertion defaults.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Baseline {
    Insertion,
    Adopted,
    AdoptedVariation,
}

pub struct SavedTone {
    pub(crate) visit_edits: Option<usize>,
    pub(crate) variation_source: Option<&'static str>,
    pub(crate) last_structure: Option<&'static str>,
    baseline: Baseline,
    bound: Binding,
    defaults: Settings,
    recalled: CreatedGrid,
    receipt: Value,
}

pub struct Reopened {
    // Derived during replay only. Keep the journal identity stable.
    original_receipt: Option<String>,
    verified_edits: usize,
    baseline: Baseline,
    bound: Binding,
    defaults: Settings,
    source: CreatedGrid,
    current: CreatedGrid,
    actual: Settings,
    pending: Value,
    proposal: Option<Value>,
    revision: u32,
    start_id: String,
}

pub struct ReopenedUpdate {
    session: Reopened,
    next: Binding,
    delta: Delta,
    observed: CreatedGrid,
    completed: usize,
    begun: bool,
}

fn pin(sample: &CreatedGrid) -> Result<String> {
    Ok(digest(&serde_json::to_vec(&sample.report(true)?)?))
}

impl SavedTone {
    /// Require the complete original working session and every CREATE,
    /// departure and return observation. Never promote a snapshot.
    pub fn from_save(
        session: Session,
        draft: &Draft,
        isolation: Isolation,
        evidence: CatalogSaveEvidence,
        catalog: &Catalog,
    ) -> Result<(Self, Value)> {
        let last_structure = session.history.last_structure;
        let defaults = session.history.defaults.clone();
        let bound = session.next(draft, catalog)?;
        let plan = CatalogSavePlan::new(session, draft, isolation)?;
        let receipt = plan.verify(&evidence)?;
        let mut saved = Self::verified(
            bound,
            defaults,
            evidence.recalled,
            receipt,
            Baseline::Insertion,
        )?;
        saved.last_structure = last_structure;
        Ok((saved, plan.review().clone()))
    }

    fn verified(
        mut bound: Binding,
        defaults: Settings,
        recalled: CreatedGrid,
        receipt: Value,
        baseline: Baseline,
    ) -> Result<Self> {
        recalled.reopen_binding(&bound.draft.doc.name)?;
        bound.reopened = true;
        ensure!(
            receipt["persisted_across_recall"] == true
                && receipt["definition_id"] == bound.draft.id()?
                && receipt["destination"] == recalled.position()
                && receipt["name"] == bound.draft.doc.name
                && receipt.get("checked_route")
                    == bound.saved_route(recalled.working_grid())?.as_ref()
                && bound.inspect(recalled.working_grid(), false)? == bound.requested(&defaults),
            "the recalled QC settings do not match the saved definition"
        );
        Ok(Self {
            visit_edits: None,
            last_structure: None,
            variation_source: None,
            baseline,
            bound,
            defaults,
            recalled,
            receipt,
        })
    }

    /// Attach one replayed visit to the exact original or variation. A
    /// confirmation with no settings requests proves reopening only.
    pub fn with_visit(mut self, visit: &Reopened, catalog: &Catalog) -> Result<Self> {
        let repeat = visit.preview_cached(visit.draft(), catalog)?;
        ensure!(
            self.visit_edits.is_none()
                && visit.original_receipt.as_ref()
                    == Some(&digest(&serde_json::to_vec(&self.receipt)?))
                && pin(&self.recalled)? == pin(&visit.source)?
                && visit.pending == json!([])
                && repeat["can_apply"] == true
                && repeat["request_count"] == 0
                && repeat["pending_manual_changes"] == json!([])
                && visit
                    .bound
                    .saved_route(visit.current.working_grid())?
                    .as_ref()
                    == self.receipt.get("checked_route"),
            "expected a matching QC reopen with a verified route and no pending changes"
        );
        self.visit_edits = Some(visit.verified_edits);
        Ok(self)
    }

    pub fn receipt(&self) -> &Value {
        &self.receipt
    }

    pub(crate) fn inventory_scope(&self) -> Result<(String, &str)> {
        let target = Catalog::from_target(self.recalled.target_data().1)?;
        Ok((target.draft_sha().to_owned(), self.recalled.device()))
    }

    pub(crate) fn inventory_blocks(&self) -> impl Iterator<Item = (u32, &str)> {
        self.bound
            .blocks
            .values()
            .map(|trial| (trial.id, trial.name.as_str()))
    }

    pub fn position(&self) -> u8 {
        self.recalled.position()
    }

    pub fn check_definition(&self, draft: &Draft) -> Result<()> {
        ensure!(
            self.bound.draft.id()? == draft.id()? && self.bound.draft.library == draft.library,
            "reopen requires the original saved definition and library. Make revisions after reopening"
        );
        Ok(())
    }

    pub fn reopen(
        self,
        draft: &Draft,
        catalog: &Catalog,
        first: &CreatedGrid,
        second: CreatedGrid,
    ) -> Result<Reopened> {
        self.check_definition(draft)?;
        let name = &draft.doc.name;
        let pos = self.position() as usize;
        let prior = self.recalled.reopen_binding(name)?;
        let new = first.reopen_binding(name)?;
        let original_catalog = self.recalled.target_data().1;
        let live_catalog = first.target_data().1;
        ensure!(
            first.position() == self.position()
                && first.scene() == 'A'
                && prior.observed_us < new.observed_us
                && prior.device == new.device
                && prior.setlist == new.setlist
                && prior.preset == new.preset
                && prior.records[pos] == new.records[pos]
                && (original_catalog == live_catalog
                    || Repository::read(original_catalog)
                        .compare(&Repository::read(live_catalog))
                        .compatible),
            "select the saved QC preset on the original device, firmware, setlist, position and Scene A"
        );
        catalog.check_trial_device(first.device())?;
        first.confirm_reopened(&second, name)?;
        ensure!(
            second.dirty() || self.recalled.working_grid() == second.working_grid(),
            "clean QC preset differs from the verified recall"
        );
        self.bound.saved_route(second.working_grid())?;
        let expected = self.bound.requested(&self.defaults);
        let actual = Delta::observed(
            &self.bound,
            &expected,
            self.recalled.working_grid(),
            second.working_grid(),
        )?;
        ensure!(
            !second.dirty() || actual != expected,
            "unexplained QC edit marker. Keep the working preset intact"
        );
        let matches = Delta::new(
            &expected,
            &actual,
            &self.defaults,
            &self.bound,
            second.working_grid(),
            Some(catalog),
        )?;
        ensure!(
            matches.steps.is_empty() && matches.review["can_apply"] == true,
            "reopening must never require a QC edit"
        );
        let start_id = digest(&serde_json::to_vec(&(
            "qc-reopen-v1",
            &self.receipt,
            draft.id()?,
            pin(first)?,
            pin(&second)?,
        ))?);
        Ok(Reopened {
            original_receipt: Some(digest(&serde_json::to_vec(&self.receipt)?)),
            verified_edits: 0,
            baseline: self.baseline,
            bound: self.bound,
            defaults: self.defaults,
            source: self.recalled,
            current: second,
            actual,
            pending: matches.review["pending_manual_changes"].clone(),
            proposal: matches.review.get("manual_revision").cloned(),
            revision: 0,
            start_id,
        })
    }
}

impl Reopened {
    pub fn draft(&self) -> &Draft {
        &self.bound.draft
    }

    pub fn resolve_sound(&self, expected: &str) -> Result<super::super::Resolution> {
        self.require_portable()?;
        ensure!(
            self.pending == json!([])
                && self.actual == self.bound.requested(&self.defaults)
                && self.actual == self.bound.inspect(self.current.working_grid(), false)?,
            "reconcile manual QC settings before acceptance"
        );
        let origin = if self.baseline == Baseline::Adopted {
            "adopted"
        } else {
            "reopened"
        };
        super::super::Resolution::catalog(
            origin,
            self.draft(),
            expected,
            self.current.working_grid(),
        )
    }
    pub fn position(&self) -> u8 {
        self.current.position()
    }
    pub(in crate::qc) fn name(&self) -> &str {
        &self.draft().doc.name
    }
    pub fn current(&self) -> &CreatedGrid {
        &self.current
    }
    pub fn start_id(&self) -> &str {
        &self.start_id
    }

    fn describe_preserved(&self, report: &mut Value) -> Result<()> {
        if self.baseline == Baseline::Insertion {
            return Ok(());
        }
        self.describe_plugins(report);
        let grid = crate::qc::decode_binary(self.source.working_grid())?;
        if !grid.stomp_mode_assignments.is_empty() {
            report["preserved_primary_latches"] = json!({
                "count":grid.stomp_mode_assignments.len(), "editable":false, "included_in_draft":false
            });
        }
        if let Some(pc) = self.source.preserved_load(self.name())? {
            report["preserved_on_load"] = json!({
                "channel":pc.channel,"program_change":pc.param3,"bank_select":false,
                "editable":false,"included_in_draft":false,"requires_paired_variation":true,
                "preset_load_can_discard_unsaved_h90_edits":true
            });
        }
        Ok(())
    }

    pub fn status(&self) -> Result<Value> {
        let draft = self.draft();
        let mut value = json!({"format":"rigzen.tone.reopened","version":1,
            "name":draft.doc.name,"position":self.position(),"start_id":self.start_id,
            "revision":self.revision,"definition":draft.doc,"definition_id":draft.id()?,
            "source_recall_verified":self.baseline != Baseline::Adopted,"dirty":self.current.dirty(),
            "working_sha256":digest(self.current.working_grid()),"observation_sha256":pin(&self.current)?,
            "active_scene":self.current.scene(),"saved":false,"h90_required":false,
            "working":self.bound.describe(&self.actual),"pending_manual_changes":self.pending,
            "library_sha256":draft.library,"catalog_sha256":draft.doc.catalog_sha256,
            "permits_structure":false,"permits_insertions":false,"permits_routing":false,
            "permits_save":false,"permits_discard":false,"audio_verified":false});
        let baseline = if self.baseline != Baseline::Insertion {
            "adopted_baseline"
        } else {
            "insertion_defaults"
        };
        value[baseline] = self.bound.describe(&self.defaults);
        if self.baseline != Baseline::Insertion {
            value["adopted_working_grid"] = (self.baseline == Baseline::Adopted).into();
            value["source_observations"] = 2.into();
            value["source_overwrite_allowed"] = false.into();
            value["editable_projection_only"] = true.into();
            value["requires_original_session"] = true.into();
            value["independent_saved_bytes_verified"] = false.into();
        }
        if let Some(p) = &self.proposal {
            value["manual_revision"] = p.clone();
        }
        if draft.doc.routed() {
            draft.describe_route(&mut value)?;
        }
        sidechain::status(draft, self.current.working_grid(), &mut value)?;
        if let Some(route) = self.bound.saved_route(self.current.working_grid())? {
            value["checked_route"] = route;
        }
        self.describe_preserved(&mut value)?;
        self.bound.pin_mic_scope(&mut value)?;
        Ok(value)
    }

    fn plan(
        &self,
        draft: &Draft,
        catalog: &Catalog,
        observed: &CreatedGrid,
    ) -> Result<(Binding, Delta)> {
        catalog.check_trial_device(observed.device())?;
        self.check_plugins(observed)?;
        let next = self.bound.continuation(draft, catalog, Purpose::Working)?;
        ensure!(
            self.bound.saved_route(observed.working_grid())?
                == next.saved_route(observed.working_grid())?,
            "keep the verified QC route when editing a reopened preset"
        );
        ensure!(
            self.baseline == Baseline::Insertion
                || self.bound.assignments.len() == next.assignments.len(),
            "keep the original scene assignments of the adopted QC preset"
        );
        let actual = Delta::observed(
            &self.bound,
            &self.actual,
            self.current.working_grid(),
            observed.working_grid(),
        )?;
        let old = self.bound.requested(&self.defaults);
        let mut delta = Delta::new(
            &old,
            &actual,
            &self.defaults,
            &next,
            observed.working_grid(),
            Some(catalog),
        )?;
        self.check_plugin_revision(&next, &delta, &actual)?;
        let review = &mut delta.review;
        self.describe_preserved(review)?;
        review["mode"] = "qc_reopened".into();
        review["position"] = self.position().into();
        review["revision"] = self
            .revision
            .checked_add(1)
            .context("too many QC revisions")?
            .into();
        review["previous_definition_id"] = self.draft().id()?.into();
        review["start_id"] = self.start_id.clone().into();
        review["dirty"] = observed.dirty().into();
        review["phase"] = if delta.steps.is_empty() {
            "inspect"
        } else {
            "settings"
        }
        .into();
        review["working_changed_since_last_revision"] =
            (self.current.working_grid() != observed.working_grid()).into();
        review["preview_id"] = digest(&serde_json::to_vec(review)?).into();
        Ok((next, delta))
    }

    pub fn preview_cached(&self, draft: &Draft, catalog: &Catalog) -> Result<Value> {
        let mut review = self.plan(draft, catalog, &self.current)?.1.review;
        review["device_access"] = false.into();
        review["last_verified_only"] = true.into();
        Ok(review)
    }

    pub fn preview(
        self,
        draft: &Draft,
        catalog: &Catalog,
        observed: CreatedGrid,
    ) -> Result<ReopenedUpdate> {
        let cached = self.preview_cached(draft, catalog)?;
        self.current
            .reopened_successor(&observed, &self.draft().doc.name, 'A')?;
        self.check_marker(&self.current, &observed)?;
        let (next, delta) = self.plan(draft, catalog, &observed)?;
        require_safe_adoption(&cached, &delta.review)?;
        Ok(ReopenedUpdate {
            session: self,
            next,
            delta,
            observed,
            completed: 0,
            begun: false,
        })
    }

    // A named QC preset can clear its marker when the final edit returns
    // every byte to its verified recall. Never infer the grid from the flag.
    fn check_marker(&self, previous: &CreatedGrid, after: &CreatedGrid) -> Result<()> {
        ensure!(
            if after.dirty() {
                previous.dirty() || previous.working_grid() != after.working_grid()
            } else {
                after.working_grid() == self.source.working_grid()
            },
            "QC working edit marker changed unexpectedly. Keep the working preset intact"
        );
        Ok(())
    }

    pub fn original(&self) -> &CreatedGrid {
        &self.source
    }
    pub(in crate::qc) fn library(&self) -> Option<&AssetLibrary> {
        self.bound.library.as_ref()
    }
    pub(in crate::qc) fn variation(
        &self,
        draft: &Draft,
        catalog: &Catalog,
        name: &str,
    ) -> Result<Draft> {
        self.require_portable()?;
        ensure!(
            self.current.dirty()
                && self.revision > 0
                && self.source.working_grid() != self.current.working_grid()
                && self.draft().id()? == draft.id()?
                && draft.library == self.draft().library
                && self.pending == json!([])
                && self.actual == self.bound.requested(&self.defaults)
                && self.actual == self.bound.inspect(self.current.working_grid(), false)?,
            "apply a revised QC definition and reconcile manual changes before saving a variation"
        );
        let mut doc = draft.doc.clone();
        doc.name = name.into();
        let changed = Draft::parse(&serde_json::to_vec(&doc)?, catalog)?;
        // A variation retains the saved route. Placement-only restrictions
        // (Normal and no sidechain) would reject this already checked grid.
        let current = self.bound.continuation(draft, catalog, Purpose::Working)?;
        current.saved_route(self.current.working_grid())?;
        let bound = Binding::checked(&changed, catalog, Purpose::Working)?;
        ensure!(
            bound.library == self.bound.library && bound.requested(&self.defaults) == self.actual,
            "QC variation settings or assets changed"
        );
        Ok(changed)
    }

    pub(in crate::qc) fn saved_variation(
        mut self,
        draft: Draft,
        recalled: CreatedGrid,
        receipt: Value,
    ) -> Result<SavedTone> {
        self.bound.draft = draft;
        let baseline = match self.baseline {
            Baseline::Insertion => Baseline::Insertion,
            _ => Baseline::AdoptedVariation,
        };
        let mut saved =
            SavedTone::verified(self.bound, self.defaults, recalled, receipt, baseline)?;
        // Only a direct edit of a twice-observed preset is an adoption.
        // Reopening a recalled copy is a regular visit, even with opaque defaults.
        saved.variation_source = Some(if self.baseline == Baseline::Adopted {
            "adopted"
        } else {
            "reopened"
        });
        Ok(saved)
    }
}

impl ReopenedUpdate {
    pub fn review(&self) -> &Value {
        &self.delta.review
    }
    pub fn observed(&self) -> &CreatedGrid {
        &self.observed
    }
    pub fn require_preview(&self, id: &str) -> Result<()> {
        ensure!(
            self.review()["can_apply"] == true && self.review()["preview_id"] == id,
            "stale or conflicted reopened QC preview. Check the current grid again"
        );
        Ok(())
    }
    pub(in crate::qc) fn library(&self) -> Option<&AssetLibrary> {
        self.next.library.as_ref()
    }
    pub(in crate::qc) fn count(&self) -> usize {
        self.delta.steps.len()
    }
    pub(in crate::qc) fn begin(&mut self, id: &str, sample: CreatedGrid) -> Result<()> {
        self.require_preview(id)?;
        ensure!(!self.begun, "QC update already attempted");
        self.session.check_plugins(&sample)?;
        self.observed
            .confirm_reopened(&sample, &self.next.draft.doc.name)?;
        self.observed = sample;
        self.begun = true;
        Ok(())
    }
    fn step(&self) -> Result<&Step> {
        ensure!(self.begun, "missing fresh QC named preflight");
        let step = self
            .delta
            .steps
            .get(self.completed)
            .context("no further QC revisions")?;
        ensure!(
            step.active_scene() == self.observed.scene(),
            "wrong QC scene"
        );
        Ok(step)
    }
    pub(in crate::qc) fn projects_original(&self) -> Result<bool> {
        Ok(self
            .step()?
            .project(&self.next, self.observed.working_grid())?
            == self.session.source.working_grid())
    }
    pub(in crate::qc) fn request(&self, id: u64) -> Result<(u16, Vec<u8>, char)> {
        let step = self.step()?;
        let (command, bytes) = step.request(&self.next, id, self.completed)?;
        Ok((command, bytes, step.next_scene()))
    }
    pub(in crate::qc) fn accept(&mut self, after: CreatedGrid) -> Result<()> {
        let step = self.step()?;
        self.session.check_plugins(&after)?;
        self.observed
            .reopened_successor(&after, &self.next.draft.doc.name, step.next_scene())?;
        step.compare(
            &self.next,
            self.observed.working_grid(),
            after.working_grid(),
        )?;
        self.session.check_marker(&self.observed, &after)?;
        self.observed = after;
        self.completed += 1;
        Ok(())
    }
    pub(in crate::qc) fn finish(self, independent: CreatedGrid) -> Result<(Reopened, Value)> {
        ensure!(
            self.begun && self.completed == self.count() && self.observed.scene() == 'A',
            "incomplete reopened QC revision"
        );
        self.session.check_plugins(&independent)?;
        self.observed
            .reopened_successor(&independent, &self.next.draft.doc.name, 'A')?;
        self.session.check_marker(&self.observed, &independent)?;
        ensure!(
            self.observed.working_grid() == independent.working_grid()
                && self.review()["expected_working_sha256"] == digest(independent.working_grid())
                && self.next.inspect(independent.working_grid(), false)? == self.delta.result,
            "QC working readback differs from the revised sound"
        );
        let mut report = self.delta.review;
        report["verified_readback"] = true.into();
        report["observation_sha256"] = pin(&independent)?.into();
        report["working_sha256"] = digest(independent.working_grid()).into();
        report["directory_unchanged"] = true.into();
        report["preset_switched"] = false.into();
        let edits = self
            .delta
            .steps
            .iter()
            .filter(|s| !matches!(s, Step::Select { .. }))
            .count();
        let result = Reopened {
            verified_edits: self
                .session
                .verified_edits
                .checked_add(edits)
                .context("too many QC edits")?,
            bound: self.next,
            current: independent,
            revision: self.session.revision + 1,
            actual: self.delta.result,
            pending: report["pending_manual_changes"].clone(),
            proposal: report.get("manual_revision").cloned(),
            ..self.session
        };
        Ok((result, report))
    }
    pub fn verify(
        mut self,
        id: &str,
        mut read: impl FnMut(usize) -> Result<CreatedGrid>,
        independent: CreatedGrid,
    ) -> Result<(Reopened, Value)> {
        self.begin(id, read(0)?)?;
        for n in 1..=self.count() {
            self.accept(read(n)?)?;
        }
        self.finish(independent)
    }
}
