//! Selection is the only operation that may leave the reviewed clean
//! starting grid. It cannot place a block, discard an edit or save a preset.
use super::*;

pub struct Start {
    review: Value,
    checked: VacantGrid,
    position: u8,
    bound: Binding,
}

pub struct SelectionPermit {
    plan: Start,
    begun: bool,
}

pub(super) fn fingerprint(grid: &VacantGrid) -> Result<String> {
    Ok(digest(&serde_json::to_vec(&grid.report(true)?)?))
}

pub(in crate::qc) fn successor(
    prior: &VacantGrid,
    next: &VacantGrid,
    position: u8,
    dirty: bool,
) -> Result<()> {
    let (directory, catalog) = prior.target_data();
    let (listing, raw) = next.target_data();
    ensure!(
        prior.observed_us() < next.observed_us()
            && prior.device() == next.device()
            && next.position() == position
            && next.dirty() == dirty
            && next.scene() == 'A'
            && next.working_title()?.is_empty()
            && directory == listing,
        "QC position, scene, device, directory, title, dirty state or observation order changed"
    );
    ensure!(
        catalog == raw
            || Repository::read(catalog)
                .compare(&Repository::read(raw))
                .compatible,
        "QC model declarations changed"
    );
    Ok(())
}

pub(in crate::qc) fn confirm(prior: &VacantGrid, next: &VacantGrid) -> Result<()> {
    successor(prior, next, prior.position(), prior.dirty())?;
    ensure!(
        prior.working_grid() == next.working_grid(),
        "QC working grid changed after review"
    );
    Ok(())
}

pub(in crate::qc) fn blank(grid: &VacantGrid) -> Result<()> {
    let report = blank_review(grid, grid.report(false)?);
    ensure!(
        report["structural_checks_passed"] == true
            && report["occupied_working_cells"] == 0
            && report["nonempty_midi_records"] == 0
            && report["stomp_mappings"] == 0
            && grid.working_title()?.is_empty(),
        "catalog tones require a clean vacant QC position on Scene A without MIDI, stomps or a title"
    );
    Ok(())
}

impl Start {
    fn bind(draft: &Draft, catalog: &Catalog) -> Result<(Binding, String)> {
        let bound = Binding::new(draft, catalog, Purpose::Working)?;
        Ok((bound, catalog.target_sha()?))
    }

    /// Reject unsupported definitions and untrusted catalog provenance
    /// before opening a transport or creating an editing session.
    pub fn validate_request(draft: &Draft, catalog: &Catalog) -> Result<()> {
        Self::bind(draft, catalog).map(|_| ())
    }

    pub fn new(
        draft: &Draft,
        catalog: &Catalog,
        before: VacantGrid,
        check: VacantGrid,
        position: u8,
    ) -> Result<Self> {
        let (bound, target) = Self::bind(draft, catalog)?;
        ensure!(
            before.position() != position,
            "choose a different vacant QC position"
        );
        blank(&before)?;
        confirm(&before, &check)?;
        let (listing, raw) = check.target_data();
        let name = &draft.doc.name;
        wire::require_available(listing, position, name)?;
        catalog.check_trial_device(check.device())?;
        ensure!(
            Catalog::from_target(raw)?.draft_sha() == target,
            "QC target catalog differs from the authoring declarations"
        );
        let routing = if draft.doc.routed() {
            bound.check_branches(check.working_grid(), true)?;
            bound.routes(check.working_grid(), None)?
        } else {
            vec![]
        };
        // An unlinked destination may have row 1 already connected, even
        // when the starting blank did not (and conversely).
        let placements = bound.blocks.len()
            + if draft.doc.linked() {
                routing.len()
            } else {
                draft.doc.splits().count()
            };
        let optional_port = usize::from(!draft.doc.linked());
        let settings = bound.max_settings_requests();
        ensure!(settings <= 998, "catalog tone exceeds QC journal capacity");
        let mut review = json!({
            "format":"rigzen.tone.catalog.start","version":1,"mode":"qc_catalog",
            "firmware":crate::firmware::COROS, "name":name,"definition_id":draft.id()?,
            "requested":draft.doc, "grid":bound.grid(), "routing":draft.route(),
            "signal_chain":draft.check()?["signal_chain"],
            "from":before.position(),"position":position,"catalog_sha256":target,
            "library_sha256":draft.library, "control_scope_sha256":bound.control_scope()?,
            "selection":{"source":before.position(),"position":position,"vacant":true,
                "before_observation_sha256":fingerprint(&before)?,"check_observation_sha256":fingerprint(&check)?},
            "working_sha256":digest(check.working_grid()),"max_preset_switches":1,
            "selection_requests":1,"min_placement_requests":placements,
            "max_placement_requests":placements+optional_port,"max_settings_requests":settings,
            "min_grid_requests":placements,"max_grid_requests":placements+optional_port+settings,
            "min_request_count":placements+1,"max_request_count":placements+1+optional_port+settings,
            "can_apply":true,"saves":0,"midi_writes":false,
            "requires_muted_monitoring":true,"reads_h90":false,"license_confirmed":false,
            "dsp_capacity_confirmed":false,"looper_transport":false,"working_only":true
        });
        if draft.doc.routed() {
            review["routing_changes"] = json!(routing);
            draft.describe_route(&mut review)?;
        }
        if bound.stereo() {
            review["stereo"] = stereo::scope(true);
        }
        review["start_id"] = digest(&serde_json::to_vec(&review)?).into();
        Ok(Self {
            review,
            checked: check,
            position,
            bound,
        })
    }

    pub fn review(&self) -> &Value {
        &self.review
    }

    pub fn selection(self, id: &str) -> Result<SelectionPermit> {
        ensure!(
            self.review["start_id"] == id,
            "review the exact QC catalog start"
        );
        Ok(SelectionPermit {
            plan: self,
            begun: false,
        })
    }

    pub fn placement(
        self,
        id: &str,
        source: VacantGrid,
        selected: VacantGrid,
    ) -> Result<Placement> {
        let permit = self.selection(id)?;
        permit.verify_vacant(&source, &selected)?;
        let bound = permit.plan.bound;
        bound.check_branches(selected.working_grid(), true)?;
        let routes = bound.routes(selected.working_grid(), None)?;
        let route = routes
            .iter()
            .any(|a| matches!(a, Action::Ports { row: 0, .. }));
        let mut steps = routes
            .into_iter()
            .map(|a| Step::route(a, None))
            .collect::<Vec<_>>();
        steps.extend(bound.insertions(None).into_iter().map(Step::Insert));
        for (i, step) in steps.iter().enumerate() {
            step.request(&bound, u64::MAX, i)?;
        }
        let mut review = json!({"format":"rigzen.tone.catalog.placement","version":1,"phase":"placement",
            "start_id":id,"definition_id":bound.draft.id()?,"grid":bound.grid(),"destination":selected.position(),
            "routing":bound.draft.route(),"route_row_1":route,"request_count":steps.len(),"can_apply":true,
            "working_only":true,"includes_save":false});
        if bound.draft.doc.routed() {
            bound.draft.describe_route(&mut review)?;
        }
        bound.pin_mic_scope(&mut review)?;
        let phase = Phase::new(review, bound, selected, steps)?;
        Ok(Placement {
            baseline: source,
            phase,
        })
    }
}

impl SelectionPermit {
    pub fn record(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec_pretty(&self.plan.review)?)
    }

    pub fn verify_vacant(&self, source: &VacantGrid, after: &VacantGrid) -> Result<Value> {
        confirm(self.current(), source)?;
        self.checked_after(source, after)
    }

    fn checked_after(&self, source: &VacantGrid, after: &VacantGrid) -> Result<Value> {
        successor(source, after, self.position(), false)?;
        blank(after)?;
        Ok(
            json!({"start_id":self.plan.review["start_id"],"position":after.position(),
            "position_verified":true,"all_directory_records_unchanged":256,
            "observed":blank_review(after,after.report(false)?),
            "source_sha256":fingerprint(source)?,"selected_sha256":fingerprint(after)?,
            "save_sent":false,"grid_edit_sent":false,"automatic_retry":false}),
        )
    }

    pub(crate) fn library(&self) -> Option<&AssetLibrary> {
        self.plan.bound.library.as_ref()
    }
    pub(crate) fn position(&self) -> u8 {
        self.plan.position
    }
    pub(crate) fn source_position(&self) -> u8 {
        self.current().position()
    }
    pub(crate) fn current(&self) -> &VacantGrid {
        &self.plan.checked
    }
    pub(crate) fn begin(&mut self, fresh: VacantGrid) -> Result<()> {
        ensure!(!self.begun, "QC selection already started");
        confirm(self.current(), &fresh)?;
        self.plan.checked = fresh;
        self.begun = true;
        Ok(())
    }

    pub(crate) fn verify(&self, after: &VacantGrid) -> Result<Value> {
        ensure!(self.begun, "missing fresh QC selection guard");
        self.checked_after(self.current(), after)
    }
}
